//! The build `asciidoctor` of one unit: a page of HTML for every `AsciiDoc`
//! document of the unit that no other document of the unit includes, built
//! with Asciidoctor.js, the program the register pins, and beside it a PDF of
//! the same document, built with Asciidoctor PDF, into a site of pages that
//! each stand alone and their PDFs, packed into one tar file and named for the
//! action that hands that file on as an artifact of the run.
//!
//! The steps run in this order, each in a group of the log, and the first that
//! fails ends the build:
//!
//! 1. **The documents of the unit**: every file below the unit's path that
//!    the check `asciidoc` checks, as `nebensound-repo files` lists it
//!    ([`Context::covered`]): a file an `[[exclude]]` takes out of the check
//!    is no document and gets no page, so what is published has been
//!    checked. Each is read as that check reads it. A symbolic link, or a file behind one, is left out with a line
//!    in the log; a file that cannot be read, or that is not UTF-8, fails by
//!    name, since Asciidoctor would read every invalid byte as U+FFFD without a
//!    message. A unit without a document fails. The version is the unit's
//!    version of the run, as the plan gives it ([`Context::version`]), and the
//!    commit the one the checkout holds, `HEAD`.
//! 2. **The pages built**: Asciidoctor.js, the pinned copy with the Node.js it
//!    runs on, loads and converts every document through the script the check
//!    `asciidoc` runs ([`ASCIIDOCTOR`](crate::run::asciidoc::ASCIIDOCTOR)), with
//!    the same limits: the safe mode `safe` with the document's own folder as
//!    the base, no extension, `allow-uri-read` unset, so nothing is read from
//!    the network. Each document becomes a standalone page with the stylesheet
//!    it names and every image it shows embedded (`linkcss` unset, `data-uri`
//!    set, neither of which the document can change), so that the site holds
//!    pages and nothing else. The documents built are those the check checks
//!    ([`checked`](crate::run::asciidoc::checked)): every one that no other
//!    includes whole, and of documents that include each other the first. A
//!    document that cannot be loaded fails the build, and so does every
//!    message Asciidoctor logs for a document built, whatever its level, at
//!    the file and line it names, or else at the document: among them a
//!    stylesheet or an image that is not found, or that lies where the
//!    document may not read. For a unit that selects the version writer
//!    `asciidoc`, a document built to which Asciidoctor gives a header with a
//!    title fails as well, at the document, where its attribute `revnumber`
//!    is not the unit's version of the run after loading, which the header of
//!    its page shows, or after converting, which the footer shows
//!    ([`unversioned`]): the script names whether there is such a header and
//!    both values, and the tool compares. So neither a header the writer reads
//!    differently from Asciidoctor nor a body that sets the version again
//!    passes in silence. The build expects the versions written: in a job the
//!    writers run before it, and outside one `write-versions` does that. A
//!    unit that does not select the writer is not held to a version. Then a
//!    page loads nothing by an address: a document that asks for icons from a
//!    font or for formulas, which a page can only load from the network,
//!    fails, and so does a page that would load anything by itself by an
//!    address ([`loads`](crate::run::html::page::loads)), each at its
//!    document; `webfonts` is unset like `linkcss`, so the default stylesheet
//!    loads no web fonts. The pages go where [`pages`] puts them.
//! 3. **The PDFs built**: Asciidoctor PDF, the pinned gems with the Ruby they
//!    run on, converts every document built into a PDF through its own script
//!    ([`ASCIIDOCTOR_PDF`](super::asciidoctor_pdf::ASCIIDOCTOR_PDF)), under
//!    the limits of the page: the safe mode `safe` with the document's own
//!    folder as the base, no extension, `allow-uri-read` unset. The theme a
//!    document names, its fonts and its images are the document's own. A
//!    document the converter cannot convert fails the build, and so does every
//!    message it logs, whatever its level, among them a theme it cannot load;
//!    a font the theme names that is not found is one it cannot convert. For
//!    a unit that selects the version writer `asciidoc`, a document is held
//!    to the version of the run as for its page, at the two moments its PDF
//!    can show it ([`Product::Pdf`]): after loading, when a title page is
//!    drawn, and after converting, when the running content of every page
//!    is. Every file the converter reads for a document has to lie below the
//!    document's folder or in the pinned copy
//!    ([`outside`](super::asciidoctor_pdf::outside)). A character the
//!    converter does not draw as itself in the font it sets it in, which it
//!    would replace without a message, fails the build at the document,
//!    unless it shows nothing or is a space and nothing visible takes its
//!    place ([`undrawn`](super::asciidoctor_pdf::undrawn)). Every gem
//!    `RubyGems` activated has to be part of the Ruby the converter ran on,
//!    a default gem in the version it ships or the one version of a gem it
//!    bundles, or the build fails and names the gem
//!    ([`unpinned`](super::asciidoctor_pdf::unpinned)). Each PDF goes
//!    beside its page, named as its document
//!    ([`pdf`](super::asciidoctor_pdf::pdf)).
//! 4. **The site packed**: the pages and the PDFs, packed by the tool into
//!    one plain tar file, [`TAR`], in the build's folder ([`pack`]), and its
//!    SHA-256 named.
//!    No program starts for it. Everything else the build wrote lies in a
//!    folder of the work inside it, which then goes, so the build leaves that
//!    one file.
//!
//! The artifact is named after the unit's path, its version and the commit:
//! `site-<path>@<version>@<sha>`, the path percent-encoded as for a crate
//! ([`encoded`]). The step's outputs `artifact` and `path` give the name and
//! the one file, [`TAR`], which stays in the build's folder in the temporary
//! directory once the build passed.
//!
//! Node.js starts in the repository root, with the search path of the run and
//! its own folder in front, as it starts for the check, and so does Ruby.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::Context;
use super::asciidoctor_pdf;
use super::cargo_package::{encoded, sha256};
use crate::path::RelativePath;
use crate::repository::{Unread, left_out, read_text};
use crate::run::asciidoc;
use crate::run::html::page::Load;
use crate::setup::find;
use crate::workflow::{self, Log};

/// The document whose page is the front page of a site of several pages, at
/// the unit's root.
pub const FRONT: &str = "index.adoc";

/// The front page of a site, at its root.
pub const INDEX: &str = "index.html";

/// The folder of the build's folder Asciidoctor writes every page into, by
/// the place of its document in the job.
const CONVERTED: &str = "converted";

/// The folder of the build's folder that holds the site until it is packed.
pub(super) const SITE: &str = "site";

/// The folder of the build's folder Asciidoctor PDF writes every PDF into, by
/// the place of its document in its job.
const PDFS: &str = "pdfs";

/// The one file a site is handed on as: a plain tar of its pages, under the
/// name and in the form GitHub Pages documents for a site.
pub const TAR: &str = "artifact.tar";

/// The name of the artifact of the unit at `path`: see [`encoded`].
#[must_use]
pub fn artifact(path: &str, version: &str, commit: &str) -> String {
    format!("site-{}@{version}@{commit}", encoded(path))
}

/// The page of a document at this path: the same path with `.html` in place
/// of the extension of its last part, or behind it where it has none.
#[must_use]
pub fn page(document: &str) -> String {
    format!("{}.html", asciidoc::without_extension(document))
}

/// Where the page of each document built goes in the site, each with its
/// document, both as paths from the unit's folder, in the order given.
///
/// A site has `index.html` at its root. A unit that builds exactly one
/// document gets that document as `index.html`, whatever it is called. Of
/// several, each becomes a page at its own path ([`page`]), and one of them
/// has to be [`FRONT`] at the unit's root, whose page is `index.html`.
///
/// # Errors
///
/// Returns a sentence that names the unit, `unit` as it is shown, when
/// several documents are built and none of them is [`FRONT`], or when two
/// documents would become the same page.
pub fn pages<'d>(unit: &str, documents: &[&'d str]) -> Result<Vec<(&'d str, String)>, String> {
    let pages: Vec<(&str, String)> = match documents {
        [only] => vec![(*only, INDEX.to_owned())],
        several => {
            if !several.contains(&FRONT) {
                return Err(format!(
                    "'{unit}' builds {} documents, and none of them is {FRONT} at its root: a site \
                     of several pages has the page of {FRONT} as its front page, {INDEX}.",
                    several.len()
                ));
            }
            several
                .iter()
                .map(|document| (*document, page(document)))
                .collect()
        }
    };
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for (document, page) in &pages {
        if let Some(other) = seen.insert(page, document) {
            return Err(format!(
                "'{other}' and '{document}' of '{unit}' would both become the page {page}."
            ));
        }
    }
    Ok(pages)
}

/// What a document is built into, and the places of it that show its
/// version: one drawn from the header as loading left it, and one drawn
/// after the body is converted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Product {
    /// A page: its header shows the version after loading, its footer after
    /// converting.
    Page,
    /// A PDF, which shows the version where it shows one at all: on a title
    /// page, which only a book or a document that sets `title-page` has,
    /// drawn before the body, with the version after loading; and in the
    /// running content of its pages, the header and the footer, where a theme
    /// fills it with the version, drawn once the whole body is converted,
    /// with the version after converting.
    Pdf,
}

impl Product {
    /// What it is called.
    fn noun(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Pdf => "PDF",
        }
    }

    /// The places that show the version after loading and after converting.
    fn places(self) -> (&'static str, &'static str) {
        match self {
            Self::Page => ("header", "footer"),
            Self::Pdf => ("title page", "running content"),
        }
    }

    /// Where it would show `early`, the version after loading, and
    /// `late`, the version after converting where that is another.
    fn showing(self, early: &str, late: Option<&str>) -> String {
        match (self, late) {
            (Self::Page, None) => {
                format!("The header and the footer of its page would show {early}")
            }
            (Self::Page, Some(late)) => {
                format!("The header of its page would show {early} and its footer {late}")
            }
            (Self::Pdf, None) => format!(
                "Its PDF would show {early} on a title page and in running content that a theme \
                 fills with the version"
            ),
            (Self::Pdf, Some(late)) => format!(
                "Its PDF would show {early} on a title page and {late} in running content that a \
                 theme fills with the version"
            ),
        }
    }
}

/// The documents built that would not state `version`, the unit's version of
/// the run, in what they are built into, `product`, each with the finding at
/// it, in the order given.
///
/// A document is held to the version when Asciidoctor gave it a header with
/// a title: its attribute `revnumber` has to be that version both after
/// loading and after converting. What shows each depends on the product: the
/// header of a page shows the first, its footer the second; the title page of
/// a PDF the first, the running content of its pages, drawn once the whole
/// body is converted, the second, each where the PDF has it ([`Product`]). One with another
/// version, an empty one or none at either point is a finding that names
/// which place of the product would show which version, and the version of
/// the run. A document without a header with a title is not held to a
/// version: the writer writes none into it.
///
/// The build cannot tell why a version is missing, so the finding names the
/// causes as conditions: versions not written before a call outside a job, a
/// header the writer reads differently from Asciidoctor, or a body that sets
/// `revnumber` again.
#[must_use]
pub fn unversioned<'d>(
    built: &[&'d asciidoc::Document],
    version: &str,
    product: Product,
) -> Vec<(&'d str, String)> {
    let noun = product.noun();
    let (early, late) = product.places();
    let holds = |value: Option<&str>| value == Some(version);
    built
        .iter()
        .filter(|document| {
            document.titled
                && !(holds(document.revnumber.as_deref()) && holds(document.converted.as_deref()))
        })
        .map(|&document| {
            let header = shown(document.revnumber.as_deref());
            let footer = (document.revnumber != document.converted)
                .then(|| shown(document.converted.as_deref()));
            let places = product.showing(&header, footer.as_deref());
            let message = format!(
                "{places}, and the version of this run is {version}, so its {noun} would not \
                 state the version it was built from. Outside a job, write the versions first \
                 (nebensound-repo write-versions). Where the {early} shows another version or \
                 none although the version writer asciidoc wrote this document, the writer reads \
                 this header differently from Asciidoctor: write the title on one line with no \
                 block metadata above it, keep entries of revnumber and blank lines out of the \
                 conditions in the header, let no include in the header set revnumber or end the \
                 header, and leave no continued value open at its end. Where the {late} differs \
                 from the {early}, the body sets revnumber, through an entry, a \
                 {{set:revnumber:…}} or an include: leave revnumber to the header."
            );
            (document.file.as_str(), message)
        })
        .collect()
}

/// A value of `revnumber` as a finding names it.
fn shown(value: Option<&str>) -> String {
    match value {
        None => "no version".to_owned(),
        Some("") => "an empty version".to_owned(),
        Some(found) => format!("the version {found}"),
    }
}

/// The site in the folder `site`, packed as a plain tar, the same bytes for
/// the same pages.
///
/// The tar holds everything below the folder at its path from there, without
/// an entry for the folder itself: each folder (mode `755`) before what it
/// holds, and in a folder the names in the order of their bytes. Every entry
/// is a file (mode `644`) or a folder, in the ustar format, with the
/// modification time 0 and the owner and group 0 without names. A file is
/// read whatever links to it, so the tar holds no link of either kind.
///
/// # Errors
///
/// Returns the error of the folder or of the tar: anything in the folder that
/// is neither a file nor a folder, such as a symbolic link, or a path the
/// ustar format cannot hold, each named by its path in the site.
pub fn pack(site: &Path) -> io::Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    add(&mut builder, site, Path::new("")).and_then(|()| builder.into_inner())
}

/// Everything in `folder`, which is `inside` in the site, added to the tar.
fn add(builder: &mut tar::Builder<Vec<u8>>, folder: &Path, inside: &Path) -> io::Result<()> {
    fs::read_dir(folder)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<Vec<OsString>>>()
        })
        .and_then(|mut names| {
            names.sort();
            names.iter().try_for_each(|name| {
                let path = folder.join(name);
                let name = inside.join(name);
                fs::symlink_metadata(&path).and_then(|metadata| {
                    let kind = metadata.file_type();
                    if kind.is_dir() {
                        append(builder, tar::EntryType::Directory, 0o755, &name, &[])
                            .and_then(|()| add(builder, &path, &name))
                    } else if kind.is_file() {
                        fs::read(&path).and_then(|bytes| {
                            append(builder, tar::EntryType::Regular, 0o644, &name, &bytes)
                        })
                    } else {
                        Err(io::Error::other(format!(
                            "{} is neither a file nor a folder, and a site holds nothing else",
                            name.display()
                        )))
                    }
                })
            })
        })
}

/// One entry of the tar, with the fixed time, owner and group.
///
/// The name goes into the header itself, where the ustar format holds it,
/// and a name it cannot hold fails by its path: the `tar` library would
/// otherwise write it as an extra entry of GNU's, which is neither a file nor
/// a folder.
fn append(
    builder: &mut tar::Builder<Vec<u8>>,
    kind: tar::EntryType,
    mode: u32,
    name: &Path,
    bytes: &[u8],
) -> io::Result<()> {
    let mut header = tar::Header::new_ustar();
    header.set_entry_type(kind);
    header.set_size(bytes.len() as u64);
    header.set_mode(mode);
    header.set_mtime(0);
    header.set_uid(0);
    header.set_gid(0);
    header
        .set_path(name)
        .map_err(|error| {
            io::Error::other(format!(
                "{} cannot be named in a tar in the ustar format: {error}",
                name.display()
            ))
        })
        .and_then(|()| {
            header.set_cksum();
            builder.append(&header, bytes)
        })
}

/// The folders of one build of a site: the folder of the product, which is
/// kept and in the end holds [`TAR`] alone, and inside it the folder of the
/// work, which is dropped before the product is handed on. The work holds the
/// site in its folder [`SITE`], and here also the job, what Asciidoctor gave
/// and the pages it wrote. The build `static` lays out its site in the same
/// folders.
pub(super) struct Folders {
    pub(super) product: tempfile::TempDir,
    pub(super) work: tempfile::TempDir,
}

/// The documents of the unit, as the build carries them from step to step.
struct Found {
    /// The documents, as paths from the repository root, in path order.
    files: Vec<String>,
    /// The unit's version of the run.
    version: String,
    artifact: String,
}

/// A library the register pins, Asciidoctor.js or Asciidoctor PDF, the
/// pinned copy, and how to start it.
struct Library {
    /// The runtime it runs on: Node.js or Ruby.
    runtime: PathBuf,
    /// The search path it gets: the run's, with the folder of the runtime in
    /// front.
    search_path: std::ffi::OsString,
    /// The folder of the pinned copy.
    folder: PathBuf,
}

/// A document of the unit that the build made a page of.
struct Built {
    /// The document, as a path from the repository root.
    file: String,
    /// The document, as a path from the unit's folder.
    document: String,
    /// Its page, as a path in the site.
    page: String,
}

/// Runs the build; whether it passed.
pub(super) fn run(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> bool {
    steps(context, unit, log).is_some()
}

fn steps(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<()> {
    let found = log.step("Find the documents of the unit", |log| {
        documents(context, unit, log)
    })?;
    let (folders, built) = log.step("Build the pages", |log| build(context, unit, &found, log))?;
    log.step("Build the PDFs", |log| {
        pdfs(context, unit, &found, (folders.work.path(), &built), log)
    })?;
    let tar = log.step("Pack the site", |log| packed(unit, folders, log))?;
    match workflow::output(
        context.variables,
        &[
            ("artifact", &found.artifact),
            ("path", &tar.to_string_lossy()),
        ],
    ) {
        Ok(()) => Some(()),
        Err(message) => {
            log.error(&message);
            None
        }
    }
}

/// The documents of the unit, read as the check reads them, and the name of
/// the artifact.
fn documents(context: &Context<'_>, unit: &RelativePath, log: &mut Log<'_>) -> Option<Found> {
    let shown = unit.to_string();
    let commit = match context.repository.head() {
        Ok(commit) => commit,
        Err(error) => {
            log.error(&format!("The commit of the build is not known: {error}"));
            return None;
        }
    };
    let mut files = Vec::new();
    let mut readable = true;
    for file in (context.covered)(crate::run::Check::Asciidoc.name()) {
        let path = file.to_string();
        match read_text(context.root, &path, "AsciiDoc") {
            Ok(_) => files.push(path),
            Err(Unread::LeftOut(refused)) => log.line(&left_out(&path, &refused)),
            Err(Unread::Failed(message)) => {
                log.error_on(&path, &message);
                readable = false;
            }
        }
    }
    if !readable {
        return None;
    }
    if files.is_empty() {
        log.error(&format!(
            "'{shown}' builds asciidoctor but holds no AsciiDoc document the check asciidoc \
             checks."
        ));
        return None;
    }
    let Some(version) = context.version else {
        log.error(&format!(
            "The plan gives '{shown}' no version of this run, so there is no version to name its \
             site after."
        ));
        return None;
    };
    let artifact = artifact(&shown, version, &commit);
    log.line(&format!(
        "'{shown}' holds {} AsciiDoc file(s) at {version}; its artifact is '{artifact}'.",
        files.len()
    ));
    Some(Found {
        files,
        version: version.to_owned(),
        artifact,
    })
}

/// The library the register names `name`, the pinned copy, with the
/// runtime it runs on; or nothing, with why written.
fn library(context: &Context<'_>, name: &str, log: &mut Log<'_>) -> Option<Library> {
    let register = context.register;
    let env = context.env;
    let entry = register
        .program
        .iter()
        .find(|(known, _)| known.as_str() == name);
    let location = entry
        .and_then(|(name, _)| find::locate(register, name, env))
        .filter(|location| location.pinned);
    let version = entry.map_or_else(String::new, |(_, program)| format!(" {}", program.version));
    let Some(location) = location else {
        log.error(&format!(
            "{name}{version} is not pinned in the tool's folder, and the build calls the \
             internals of the pinned copy only; `nebensound-repo setup --pinned asciidoctor` \
             installs it"
        ));
        return None;
    };
    let Some(runtime) = location.runtime else {
        let program = entry.map(|(_, program)| program);
        let runtime = program
            .and_then(|program| program.runtime.as_ref())
            .and_then(|runtime| register.runtime.get(runtime));
        let title = runtime.map_or("its runtime", |runtime| runtime.title.as_str());
        let minimum = program
            .and_then(|program| program.runtime_minimum.as_deref())
            .unwrap_or_default();
        let remedy = if runtime.is_some_and(|runtime| !runtime.download.is_empty()) {
            "; `nebensound-repo setup --pinned --with-runtimes asciidoctor` installs it".to_owned()
        } else {
            format!(": {title} comes from the computer alone, {minimum} or later")
        };
        log.error(&format!(
            "{name}{version} runs on {title}, and there is none it can run on{remedy}"
        ));
        return None;
    };
    let folder = entry
        .zip(env.folder.as_deref())
        .map(|((name, program), folder)| find::program_folder(folder, name, &program.version))
        .unwrap_or_default();
    Some(Library {
        search_path: crate::setup::install::search_path_with(&runtime, env),
        runtime,
        folder,
    })
}

/// Whether the unit selects the version writer `asciidoc`, which holds its
/// pages and its PDFs to the version of the run.
fn held(context: &Context<'_>) -> bool {
    context
        .writers
        .iter()
        .any(|writer| writer.as_str() == crate::writer::asciidoc::ASCIIDOC)
}

/// The pages of the documents built, in the folder [`SITE`] of the folder of
/// the work, with the folders, which are returned with the documents built;
/// or nothing, with why written.
fn build(
    context: &Context<'_>,
    unit: &RelativePath,
    found: &Found,
    log: &mut Log<'_>,
) -> Option<(Folders, Vec<Built>)> {
    let (folders, results) = convert(context, found, log)?;
    let built = asciidoc::checked(&results.documents);
    let findings = asciidoc::found(&built, context.root, true);
    for finding in &findings {
        let line = finding.line.map(|line| line.to_string());
        let position = line.as_deref().map(|line| (line, None));
        log.annotate(&crate::run::annotation(
            Some(&finding.file),
            position,
            &finding.message,
        ));
    }
    let held = held(context);
    let misstated = if held {
        unversioned(&built, &found.version, Product::Page)
    } else {
        Vec::new()
    };
    for (file, message) in &misstated {
        log.annotate(&crate::run::annotation(Some(file), None, message));
    }
    if !findings.is_empty() || !misstated.is_empty() {
        return None;
    }
    if held {
        log.line(&format!(
            "'{unit}' selects the version writer asciidoc, and every page whose document has a \
             header with a title states {}, the version of this run, in its header and its \
             footer.",
            found.version
        ));
    }
    let built = place(unit, folders.work.path(), &results, &built, log)?;
    Some((folders, built))
}

/// The PDF of every document built, `built`, each beside its page in the
/// folder [`SITE`] of the folder of the work `dir`; or nothing, with why
/// written.
fn pdfs(
    context: &Context<'_>,
    unit: &RelativePath,
    found: &Found,
    (dir, built): (&Path, &[Built]),
    log: &mut Log<'_>,
) -> Option<()> {
    let library = library(context, asciidoctor_pdf::NAME, log)?;
    let load_path = match crate::setup::gem::load_path(&library.folder) {
        Ok(load_path) => load_path,
        Err(message) => {
            log.error(&message);
            return None;
        }
    };
    let converted = dir.join(PDFS);
    let files: Vec<&str> = built.iter().map(|built| built.file.as_str()).collect();
    let job = serde_json::json!({ "files": files, "pdfs": converted });
    if let Err(error) = fs::create_dir(&converted)
        .and_then(|()| fs::write(dir.join(asciidoctor_pdf::JOB), job.to_string()))
    {
        log.error(&format!("no folder can be made for the PDFs: {error}"));
        return None;
    }
    let mut command = Command::new(&library.runtime);
    command
        .current_dir(context.root)
        .env("PATH", &library.search_path)
        .stdin(Stdio::null());
    asciidoctor_pdf::started(&mut command, &load_path, dir);
    let Some(printed) = log.capture(command, "Asciidoctor PDF") else {
        log.error("Asciidoctor PDF failed, so no PDF is built.");
        return None;
    };
    log.lines(&String::from_utf8_lossy(&printed));
    let results = fs::read_to_string(dir.join(asciidoctor_pdf::RESULTS))
        .map_err(|error| format!("what Asciidoctor PDF gave cannot be read: {error}"))
        .and_then(|text| asciidoctor_pdf::read(&text));
    let results = match results {
        Ok(results) => results,
        Err(message) => {
            log.error(&message);
            return None;
        }
    };
    let held = held(context);
    if judged(context, found, (&results, &library.folder), held, log) {
        return None;
    }
    if held {
        log.line(&format!(
            "'{unit}' selects the version writer asciidoc, and every PDF whose document has a \
             header with a title states {}, the version of this run, wherever its title page or \
             its running content shows the version.",
            found.version
        ));
    }
    for (index, built) in built.iter().enumerate() {
        let pdf = asciidoctor_pdf::pdf(&built.document, &built.page);
        let from = converted.join(format!("{index}.pdf"));
        if let Err(error) = fs::rename(&from, dir.join(SITE).join(&pdf)) {
            log.error(&format!(
                "the PDF {pdf} of '{}' cannot be written: {error}",
                built.document
            ));
            return None;
        }
        log.line(&format!("{} -> {pdf}", built.document));
    }
    log.line(&format!(
        "The site of '{unit}' holds {} PDF(s).",
        built.len()
    ));
    Some(())
}

/// Whether what Asciidoctor PDF gave, `results`, with the pinned copy it ran
/// from, `carried`, holds a finding, each written: a document it could not
/// convert, a PDF that states another version where the unit is `held` to
/// the version of the run, a file read outside the folder of its document, a
/// character not drawn, a message it logged, and a gem that is not the Ruby's.
fn judged(
    context: &Context<'_>,
    found: &Found,
    (results, carried): (&asciidoctor_pdf::Results, &Path),
    held: bool,
    log: &mut Log<'_>,
) -> bool {
    let documents: Vec<asciidoc::Document> = results
        .documents
        .iter()
        .map(asciidoctor_pdf::Converted::as_document)
        .collect();
    let documents: Vec<&asciidoc::Document> = documents.iter().collect();
    let mut findings = asciidoctor_pdf::failed(&results.documents, context.root);
    if held {
        findings.extend(unversioned(&documents, &found.version, Product::Pdf));
    }
    findings.extend(asciidoctor_pdf::outside(
        &results.documents,
        context.root,
        carried,
    ));
    findings.extend(asciidoctor_pdf::undrawn(
        &results.documents,
        context.root,
        carried,
    ));
    for (file, message) in &findings {
        log.annotate(&crate::run::annotation(Some(file), None, message));
    }
    let messages = asciidoc::found(&documents, context.root, true);
    for finding in &messages {
        let line = finding.line.map(|line| line.to_string());
        let position = line.as_deref().map(|line| (line, None));
        log.annotate(&crate::run::annotation(
            Some(&finding.file),
            position,
            &finding.message,
        ));
    }
    let gems = asciidoctor_pdf::unpinned(results);
    for message in &gems {
        log.annotate(&crate::run::annotation(None, None, message));
    }
    !findings.is_empty() || !messages.is_empty() || !gems.is_empty()
}

/// The site in the folder [`SITE`] of the folder of the work packed into
/// [`TAR`] in the folder of the product, and the folder of the work dropped,
/// so that the folder of the product, which is kept, holds that one file: its
/// path; or nothing, with why written.
pub(super) fn packed(unit: &RelativePath, folders: Folders, log: &mut Log<'_>) -> Option<PathBuf> {
    let Folders { product, work } = folders;
    let tar = product.path().join(TAR);
    let written =
        pack(&work.path().join(SITE)).and_then(|bytes| fs::write(&tar, &bytes).map(|()| bytes));
    drop(work);
    match written {
        Ok(bytes) => {
            let tar = product.keep().join(TAR);
            log.line(&format!("{}  {}", sha256(&bytes), tar.display()));
            log.line(&format!("The site of '{unit}' is packed into {TAR}."));
            Some(tar)
        }
        Err(error) => {
            log.error(&format!(
                "The site of '{unit}' cannot be packed into {TAR}: {error}"
            ));
            None
        }
    }
}

/// Every document converted into a page by Asciidoctor, in the folder
/// [`CONVERTED`] of the folder of the work, with the folders, which are
/// returned with what Asciidoctor gave; or nothing, with why written.
fn convert(
    context: &Context<'_>,
    found: &Found,
    log: &mut Log<'_>,
) -> Option<(Folders, asciidoc::Results)> {
    let library = library(context, asciidoc::NAME, log)?;
    let made = tempfile::Builder::new()
        .prefix("build-asciidoctor-")
        .tempdir_in(context.temp)
        .and_then(|product| {
            tempfile::tempdir_in(product.path()).map(|work| Folders { product, work })
        })
        .and_then(|folders| {
            let dir = folders.work.path();
            let converted = dir.join(CONVERTED);
            let job = serde_json::json!({ "files": found.files, "pages": converted });
            fs::create_dir(&converted)
                .and_then(|()| fs::create_dir(dir.join(SITE)))
                .and_then(|()| fs::write(dir.join(asciidoc::JOB), job.to_string()))
                .map(|()| folders)
        });
    let folders = match made {
        Ok(folders) => folders,
        Err(error) => {
            log.error(&format!(
                "no folder can be made in {} for the site: {error}",
                context.temp.display()
            ));
            return None;
        }
    };
    let mut command = Command::new(&library.runtime);
    command
        .current_dir(context.root)
        .env("PATH", &library.search_path)
        .stdin(Stdio::null());
    asciidoc::started(&mut command, &library.folder, folders.work.path());
    let Some(printed) = log.capture(command, "Asciidoctor") else {
        log.error("Asciidoctor failed, so no page is built.");
        return None;
    };
    log.lines(&String::from_utf8_lossy(&printed));
    let results = fs::read_to_string(folders.work.path().join(asciidoc::RESULTS))
        .map_err(|error| format!("what Asciidoctor gave cannot be read: {error}"))
        .and_then(|text| asciidoc::read(&text));
    match results {
        Ok(results) => Some((folders, results)),
        Err(message) => {
            log.error(&message);
            None
        }
    }
}

/// Why the page `page` of the document `built`, which holds `bytes`, does
/// not stand alone, one sentence each.
///
/// What the document asks for that a page can only load from the network,
/// icons from a font or formulas, is said with what to do instead, and the
/// page is judged only once its document asks for nothing of the kind: the
/// stylesheet, the scripts and the fonts Asciidoctor then adds would only
/// repeat the same cause. Otherwise every script the page runs and every
/// address it would load ([`loads`](crate::run::html::page::loads)).
fn loaded(built: &asciidoc::Document, page: &str, bytes: &[u8]) -> Vec<String> {
    let asked: Vec<String> = built
        .asks
        .iter()
        .map(|asked| match asked.as_str() {
            "icons" => "it asks for icons from a font (:icons: font), which its page could only \
                        load by an address: set :icons: without a value and keep the icon \
                        images beside it, where they are embedded, or leave the icons out."
                .to_owned(),
            _ => format!(
                "it asks for formulas (:{asked}:), which its page could only show with MathJax \
                 loaded by an address: leave :{asked}: out and show the formulas another way, \
                 such as images beside it."
            ),
        })
        .collect();
    if !asked.is_empty() {
        return asked;
    }
    crate::run::html::page::loads(bytes)
        .into_iter()
        .map(|load| match load {
            Load::Address { what, address } => format!(
                "its page {page} would load {what} by the address {address}: a page of the site \
                 loads nothing by an address, so embed what it names or leave it out."
            ),
            Load::Script { what } => format!(
                "its page {page} holds a script, {what}: a page of the site runs no script, \
                 since the build cannot judge what a script loads."
            ),
        })
        .collect()
}

/// The page of every document built moved from the folder [`CONVERTED`] of
/// the folder of the work `dir` to its place in the folder [`SITE`] beside
/// it, which [`pages`] decides; the pages of the other documents stay behind
/// and go with the folder of the work. The documents built, each with its
/// page, in the order given; or nothing, with why written.
fn place(
    unit: &RelativePath,
    dir: &std::path::Path,
    results: &asciidoc::Results,
    built: &[&asciidoc::Document],
    log: &mut Log<'_>,
) -> Option<Vec<Built>> {
    let shown = unit.to_string();
    let prefix = if unit.is_root() {
        String::new()
    } else {
        format!("{shown}/")
    };
    // The script writes the page of a document under its place in the job,
    // which is its place among the results.
    let placed: BTreeMap<&str, usize> = results
        .documents
        .iter()
        .enumerate()
        .map(|(index, document)| (document.file.as_str(), index))
        .collect();
    let documents: Vec<&str> = built
        .iter()
        .map(|document| {
            document
                .file
                .strip_prefix(&prefix)
                .unwrap_or(&document.file)
        })
        .collect();
    let pages = match pages(&shown, &documents) {
        Ok(pages) => pages,
        Err(message) => {
            log.error(&message);
            return None;
        }
    };
    let converted = dir.join(CONVERTED);
    let mut loading = false;
    for ((_, page), built) in pages.iter().zip(built) {
        let from = converted.join(format!("{}.html", placed[built.file.as_str()]));
        // A page that cannot be read is named when it is moved.
        let bytes = fs::read(&from).unwrap_or_default();
        for message in loaded(built, page, &bytes) {
            log.annotate(&crate::run::annotation(Some(&built.file), None, &message));
            loading = true;
        }
    }
    if loading {
        return None;
    }
    for ((document, page), built) in pages.iter().zip(built) {
        let from = converted.join(format!("{}.html", placed[built.file.as_str()]));
        let to = dir.join(SITE).join(page);
        let moved = to
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::rename(&from, &to));
        if let Err(error) = moved {
            log.error(&format!(
                "the page {page} of '{document}' cannot be written: {error}"
            ));
            return None;
        }
        log.line(&format!("{document} -> {page}"));
    }
    log.line(&format!(
        "The site of '{shown}' holds {} page(s).",
        pages.len()
    ));
    Some(
        pages
            .into_iter()
            .zip(built)
            .map(|((document, page), built)| Built {
                file: built.file.clone(),
                document: document.to_owned(),
                page,
            })
            .collect(),
    )
}
