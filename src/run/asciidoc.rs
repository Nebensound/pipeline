//! The `AsciiDoc` check: every `.adoc` and `.asciidoc` file loads and converts
//! with Asciidoctor without a message at the level of a warning or above.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

use super::{Entry, Session};

/// The name the register gives Asciidoctor.js.
pub const NAME: &str = "asciidoctor";
/// What the script is handed: the files, in the folder of what the programs
/// are handed.
pub(crate) const JOB: &str = "asciidoctor.json";
/// What Asciidoctor gave for each file, as the script writes it, in that
/// folder.
pub(crate) const RESULTS: &str = "asciidoctor-results.json";

/// What runs Asciidoctor on Node.js, through its library, for the check and
/// for the build `asciidoctor` alike.
///
/// Each file is loaded in the safe mode `safe` with its own folder as the
/// base directory, as Asciidoctor loads a document it is called on: an
/// include resolves from the folder of the file that holds it, and safe mode
/// keeps every include inside the folder of the document that is loaded. No
/// extension is registered and no option names a template, a converter or a
/// file. Three attributes are set in a way no line of the document, in its
/// header or its body, and no `{set:…}` can change: `allow-uri-read` stays
/// unset, so an include of a URL reads nothing from the network and is a
/// warning instead; `source-highlighter` stays unset, so no attribute makes
/// the library require a package for it; and `backend` stays `html5`, the
/// built-in HTML converter, so a document that names another backend neither
/// fails to load nor selects another converter. Asciidoctor has no
/// configuration file, so none is read.
///
/// For the check, a file is converted in memory, without the header and
/// footer of a standalone page, and nothing is written. For the build, the job
/// names a folder (`pages`): each file is converted into a standalone page,
/// written there as `<n>.html`, `n` its place in the job counted from 0, and
/// three more attributes are set the same way, so that the page stands alone:
/// `data-uri`, which embeds every image the page shows, `linkcss` unset,
/// which embeds the stylesheet the document names instead of linking it, and
/// `webfonts` unset, which leaves out the web fonts the default stylesheet
/// would load from the network. For each file it also writes what the
/// document asks for that a page can only load from the network (`asks`):
/// `icons` for icons from a font (`:icons: font`), `stem` for formulas; and
/// whether Asciidoctor gave the document a header with a title (`titled`),
/// with the value of the attribute `revnumber` twice, `null` where it is not
/// set: once the document was loaded and before it is converted
/// (`revnumber`), which is what the header of the page shows, and once it was
/// converted (`converted`), which is what the footer shows. Loading ends with
/// the attributes as the header left them; the body is converted after the
/// header and before the footer, so an entry of `revnumber` in the body, a
/// `{set:revnumber:…}` or an include in the body that sets it changes the
/// second value and not the first.
///
/// It reads where the pinned packages lie (`TOOLS`), what it is handed
/// (`JOB`) and where it writes what Asciidoctor gave (`RESULTS`) from its
/// environment, and writes for each file, as Asciidoctor gives them, the
/// files it included, each with whether it was included whole, why it could
/// not be loaded where it could not, and every message logged while it was
/// loaded and converted, for the tool to read ([`Results`]). Asciidoctor
/// marks an include that took only part of a file (`tag=`, `tags=`,
/// `lines=`) with `null` in place of `true`.
pub const ASCIIDOCTOR: &str = r#"
import fs from "node:fs";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const { TOOLS, JOB, RESULTS } = process.env;
const { loadFile, LoggerManager, MemoryLogger } = await import(
  pathToFileURL(join(TOOLS, "node_modules", "@asciidoctor", "core", "src", "index.js")).href
);
const { files, pages = null } = JSON.parse(fs.readFileSync(JOB, "utf8"));
const standalone = pages === null ? {} : { standalone: true };
const embedded = pages === null ? {} : { "data-uri": "", linkcss: null, webfonts: null };
const documents = [];
for (const [index, file] of files.entries()) {
  const logger = new MemoryLogger();
  LoggerManager.setLogger(logger);
  let doc = null;
  let failed = null;
  let titled = false;
  let revnumber = null;
  let converted = null;
  try {
    doc = await loadFile(file, {
      safe: "safe",
      base_dir: dirname(resolve(file)),
      sourcemap: true,
      ...standalone,
      attributes: {
        "allow-uri-read": null,
        "source-highlighter": null,
        backend: "html5",
        ...embedded,
      },
    });
    titled = doc.hasHeader();
    revnumber = doc.getAttribute("revnumber") ?? null;
    const html = await doc.convert();
    converted = doc.getAttribute("revnumber") ?? null;
    if (pages !== null) {
      fs.writeFileSync(join(pages, `${index}.html`), html);
    }
  } catch (error) {
    failed = error instanceof Error ? error.message : String(error);
  }
  const messages = logger.getMessages().map((message) => ({
    severity: message.getSeverity(),
    text: message.getText(),
    file: message.getSourceLocation()?.file ?? null,
    line: message.getSourceLocation()?.lineno ?? null,
  }));
  const includes = Object.entries(doc === null ? {} : doc.catalog.includes).map(([name, whole]) => ({
    name,
    whole: whole === true,
  }));
  const entry = { file, includes, failed, messages };
  if (pages !== null) {
    entry.asks = [];
    if (doc?.getAttribute("icons") === "font") entry.asks.push("icons");
    if (doc?.hasAttribute("stem")) entry.asks.push("stem");
    entry.titled = titled;
    entry.revnumber = revnumber;
    entry.converted = converted;
  }
  documents.push(entry);
}
fs.writeFileSync(RESULTS, JSON.stringify({ documents }));
"#;

/// A command that starts Node.js, `node`, hands it [`ASCIIDOCTOR`] with the
/// pinned copy at `tools`, and the job and the results in `folder`.
pub(crate) fn started(command: &mut Command, tools: &Path, folder: &Path) {
    command
        .args(["--input-type=module", "--eval", ASCIIDOCTOR])
        .env("TOOLS", tools)
        .env("JOB", folder.join(JOB))
        .env("RESULTS", folder.join(RESULTS));
}

/// What [`ASCIIDOCTOR`] wrote, read.
///
/// # Errors
///
/// Returns why it does not read, as a sentence for the log.
pub(crate) fn read(text: &str) -> Result<Results, String> {
    serde_json::from_str(text)
        .map_err(|error| format!("what Asciidoctor gave does not read: {error}"))
}

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    // A file that is not UTF-8 is a finding at it and is not handed to
    // Asciidoctor, which would read every invalid byte as U+FFFD without a
    // message, where a build of the document stops.
    let mut readable = true;
    let mut files = Vec::new();
    for file in session.files.clone() {
        let Some(bytes) = session.contents(&file) else {
            readable = false;
            continue;
        };
        match super::utf8(&bytes, "AsciiDoc") {
            Ok(_) => files.push(file),
            Err(finding) => {
                session.finding(&file, &finding);
                readable = false;
            }
        }
    }
    let Some(asciidoctor) = session.tool(NAME, true) else {
        return false;
    };
    // The pinned copy, which `Session::tool` takes only with its runtime
    // when it is installed with npm, as the register has it.
    let Some(node) = &asciidoctor.runtime else {
        session.log.error(
            None,
            None,
            "Asciidoctor runs on Node.js, and the register gives it no runtime to run on",
        );
        return false;
    };
    let job = serde_json::json!({ "files": files }).to_string();
    let Some(temp) = session.folder(|_| {
        let entries: Vec<Entry> = vec![
            (JOB.to_owned(), Some(job.into_bytes())),
            (RESULTS.to_owned(), Some(Vec::new())),
        ];
        entries
    }) else {
        return false;
    };
    let mut command = session.command(node, &asciidoctor.search_path);
    started(&mut command, &asciidoctor.folder, &temp);
    let ran = session.capture(command, "Asciidoctor");
    session.log.lines(&ran.text);
    let results = session.back(RESULTS).unwrap_or_default();
    let results = match read(&results) {
        Ok(results) => results,
        Err(message) => {
            session.log.error(None, None, &message);
            return false;
        }
    };
    let found = findings(&results, session.context.root);
    for finding in &found {
        let line = finding.line.map(|line| line.to_string());
        let position = line.as_deref().map(|line| (line, None));
        session
            .log
            .error(Some(&finding.file), position, &finding.message);
    }
    readable && ran.success && found.is_empty()
}

/// What the script writes: what Asciidoctor gave for each file, in the order
/// the files were handed.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Results {
    /// One entry for each file.
    pub documents: Vec<Document>,
}

/// What Asciidoctor gave for one file, loaded as a document of its own.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    /// The file, as a path from the repository root.
    pub file: String,
    /// Every file it included, at any depth.
    pub includes: Vec<Include>,
    /// Why it could not be loaded or converted, where it could not.
    pub failed: Option<String>,
    /// Every message logged while it was loaded and converted.
    pub messages: Vec<Message>,
    /// For a page, what the document asks for that a page can only load from
    /// the network: `icons` for icons from a font, `stem` for formulas.
    /// Nothing for the check.
    #[serde(default)]
    pub asks: Vec<String>,
    /// For a page, whether Asciidoctor gave the document a header with a
    /// title once it was loaded. Nothing for the check.
    #[serde(default)]
    pub titled: bool,
    /// For a page, the value of the attribute `revnumber` once the document
    /// was loaded, as its header left it: the version the header of its page
    /// shows. [`None`] where it is not set, and for the check.
    #[serde(default)]
    pub revnumber: Option<String>,
    /// For a page, the value of the attribute `revnumber` once the document
    /// was converted, after its body: the version the footer of its page
    /// shows. [`None`] where it is not set, and for the check.
    #[serde(default)]
    pub converted: Option<String>,
}

/// One file a document included.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Include {
    /// The file, as a path from the folder of the document without its
    /// extension, as Asciidoctor records it.
    pub name: String,
    /// Whether it was included whole, and not only a part of it (`tag=`,
    /// `tags=`, `lines=`), at least once.
    pub whole: bool,
}

/// One message Asciidoctor logged.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    /// Its level, as Asciidoctor names it: `DEBUG`, `INFO`, `WARN`, `ERROR`,
    /// `FATAL` or `UNKNOWN`.
    pub severity: String,
    /// What it says.
    pub text: String,
    /// The file it is about, as an absolute path, where it names one.
    pub file: Option<String>,
    /// The line in that file, where it names one.
    pub line: Option<u64>,
}

/// One finding of the check.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    /// The file, as a path from the repository root.
    pub file: String,
    /// The line, where the message names one.
    pub line: Option<u64>,
    /// What is wrong.
    pub message: String,
}

/// The findings of the documents that no other includes whole, each once.
///
/// A document included whole by another is checked inside the one that
/// includes it, where its attributes and its place are those it has there; on
/// its own it is often not a whole document. A document another includes only
/// in part (`tag=`, `tags=`, `lines=`) is checked on its own as well, since
/// the rest of it is checked nowhere else. Where documents include each other and
/// none of them is included by a document outside them, the first of them is
/// checked as if nothing included it, so that every document is checked
/// ([`checked`]).
///
/// Every message at the level of a warning or above is a finding, at the
/// file and line it names, or else at the document; a message below that
/// level is none. A document that could not be loaded is a finding at it. A
/// path from `root` in a message is written from the root.
#[must_use]
pub fn findings(results: &Results, root: &Path) -> Vec<Finding> {
    found(&checked(&results.documents), root, false)
}

/// The findings of these documents, each once, as [`findings`] writes them:
/// with `every`, every message is a finding, a message below the level of a
/// warning as well.
#[must_use]
pub fn found(documents: &[&Document], root: &Path, every: bool) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    for document in documents {
        let mut add = |finding: Finding| {
            if seen.insert(finding.clone()) {
                found.push(finding);
            }
        };
        if let Some(reason) = &document.failed {
            add(Finding {
                file: document.file.clone(),
                line: None,
                message: format!("Asciidoctor cannot load it: {}", from_root(reason, root)),
            });
        }
        for message in &document.messages {
            if !every && matches!(message.severity.as_str(), "DEBUG" | "INFO") {
                continue;
            }
            let at = message
                .file
                .as_deref()
                .and_then(|file| relative(file, root));
            let (file, line) = match at {
                Some(file) => (file, message.line),
                None => (document.file.clone(), None),
            };
            add(Finding {
                file,
                line,
                message: from_root(&message.text, root),
            });
        }
    }
    found
}

/// The documents that are checked, and that the build `asciidoctor` makes a
/// page of: first every one that no other includes whole, then, in order,
/// every one not included whole by a document taken before it.
#[must_use]
pub fn checked(documents: &[Document]) -> Vec<&Document> {
    let covers = |document: &Document| -> BTreeSet<String> {
        // Asciidoctor records an include from the folder of the document it
        // loaded, its base directory.
        let folder = document
            .file
            .rfind('/')
            .map(|slash| &document.file[..=slash]);
        // Only a file included whole is checked where it is included: of one
        // included only in part, the rest is checked nowhere else.
        let names: BTreeSet<String> = document
            .includes
            .iter()
            .filter(|include| include.whole)
            .map(|include| format!("{}{}", folder.unwrap_or_default(), include.name))
            .collect();
        documents
            .iter()
            .filter(|other| names.contains(without_extension(&other.file)))
            .map(|other| other.file.clone())
            .collect()
    };
    let covered: BTreeMap<&str, BTreeSet<String>> = documents
        .iter()
        .map(|document| (document.file.as_str(), covers(document)))
        .collect();
    let included: BTreeSet<&str> = documents
        .iter()
        .flat_map(|document| {
            covered[document.file.as_str()]
                .iter()
                .filter(move |file| **file != document.file)
                .map(String::as_str)
        })
        .collect();
    let mut reached: BTreeSet<&str> = BTreeSet::new();
    let mut checked = Vec::new();
    let roots = documents
        .iter()
        .filter(|document| !included.contains(document.file.as_str()));
    let rest = documents
        .iter()
        .filter(|document| included.contains(document.file.as_str()));
    for document in roots.chain(rest) {
        if reached.contains(document.file.as_str()) {
            continue;
        }
        reached.insert(document.file.as_str());
        reached.extend(covered[document.file.as_str()].iter().map(String::as_str));
        checked.push(document);
    }
    checked
}

/// A path from the repository root without the extension of its last part,
/// as Asciidoctor records an included file.
pub(crate) fn without_extension(file: &str) -> &str {
    let name = file.rfind('/').map_or(0, |slash| slash + 1);
    match file[name..].rfind('.') {
        Some(dot) if dot > 0 => &file[..name + dot],
        _ => file,
    }
}

/// An absolute path as a path from `root` with `/` between its parts, where
/// it lies below `root`.
fn relative(file: &str, root: &Path) -> Option<String> {
    let below = Path::new(file).strip_prefix(root).ok()?;
    let parts: Vec<String> = below
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// A text with every path below `root` written from the root.
fn from_root(text: &str, root: &Path) -> String {
    let prefix = format!("{}{}", root.display(), std::path::MAIN_SEPARATOR);
    text.replace(&prefix, "")
}
