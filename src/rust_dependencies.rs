//! The policy for the dependencies of a Rust workspace, a repository's
//! exceptions to it, and what cargo-deny reports against them.
//!
//! The policy stands once, in the defaults, under `[rust-dependencies]`
//! ([`Policy`]): the registries a package may come from, the licences it may
//! stand under, in layers by the audience the repository declares
//! ([`Policy::licenses_for`]), and how each kind of advisory counts. A
//! repository cannot change it. It adds only exceptions, each with a reason, in the one file at
//! its root the register names for cargo-deny ([`Exceptions`]): an advisory
//! that is ignored, a package whose licence is excepted, and a package whose
//! licence is clarified. The tool reads that file key by key
//! ([`Exceptions::read`]) and writes the configuration cargo-deny gets itself
//! ([`configuration`]); cargo-deny never reads a file of the repository for
//! it. Several versions of one package are no finding, so the check of bans
//! does not run.
//!
//! cargo-deny reports in JSON, one object per line on standard error;
//! [`reported`] reads each into a finding of the tool that names the package,
//! its version, the advisory or the licence, and the way out.

use serde::Deserialize;
use serde_json::Value;
use toml::{Table, Value as Toml};

use crate::Analysis;
use crate::exception::Exception;
use crate::ignored::Read;
use crate::linter_config;
use crate::model::Audience;
use crate::names::{ProgramName, Reason};
use crate::path::RelativePath;
use crate::register::Register;

/// The program of the register that checks the dependencies, whose file of
/// configuration holds a repository's exceptions.
pub const PROGRAM: &str = "cargo-deny";

/// The check that holds the dependencies of a Rust workspace to the policy.
const CHECK: &str = "rust";

/// The keys of cargo-deny's own configuration and of the policy, which a
/// repository's exceptions cannot hold: each would change the policy.
pub const POLICY_KEYS: &[&str] = &[
    "advisories",
    "bans",
    "graph",
    "licenses",
    "output",
    "registries",
    "sources",
    "targets",
    "unmaintained",
    "unsound",
    "vulnerability",
    "yanked",
];

/// The code cargo-deny gives a package whose registry's index it cannot read,
/// so that it cannot tell whether the version is yanked. By itself cargo-deny
/// makes it a warning; the call makes it an error, so that a run that cannot
/// read the index fails by name, as one that cannot fetch the advisory
/// database does, and never passes unchecked.
pub const INDEX_FAILURE: &str = "index-failure";

/// The codes cargo-deny gives the kinds of advisory of the database, each an
/// error to it unless the call says otherwise.
const ADVISORY_KINDS: [&str; 3] = ["vulnerability", "unmaintained", "unsound"];

/// The code cargo-deny gives the line that names an ignored advisory. It is a
/// note by itself, which cargo-deny leaves out at its default log level, so
/// the call makes it a warning, and [`reported`] turns it into text.
const ADVISORY_IGNORED: &str = "advisory-ignored";

/// How a kind of advisory counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    /// It fails the check.
    Error,
    /// It is a warning, which fails nothing.
    Warning,
}

impl Severity {
    /// The option of `cargo deny check` that gives a code this severity.
    #[must_use]
    pub fn option(self) -> &'static str {
        match self {
            Self::Error => "--deny",
            Self::Warning => "--warn",
        }
    }

    /// The word for it, as the register page names it.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// The policy every Rust workspace's dependencies are held to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Policy {
    /// The registries a package may come from, by the address of their
    /// index. A git source is never allowed, and neither is a dependency by
    /// path outside the repository.
    pub registries: Vec<String>,
    /// The base: the licences a package may stand under in a repository of
    /// every audience, each with the reason it is allowed. The repository's
    /// own unpublished packages are not judged.
    pub licenses: Vec<AllowedLicense>,
    /// The addition for a repository that declares the audience `internal`,
    /// whether its software is passed on or not: the licences a package may
    /// stand under there beside the base, each with the reason it is allowed.
    pub internal_licenses: Vec<AllowedLicense>,
    /// A known vulnerability.
    pub vulnerability: Severity,
    /// A version its registry has yanked.
    pub yanked: Severity,
    /// A package nobody maintains any more, a direct dependency or not.
    pub unmaintained: Severity,
    /// A package whose safe interface can be used unsoundly, a direct
    /// dependency or not.
    pub unsound: Severity,
}

impl Policy {
    /// The licences a package may stand under in a repository of `audience`:
    /// the base, and beside it the addition for `internal` when that is the
    /// audience. `public` and `customer` get the base alone, and so does a
    /// repository that declares no audience, whose phase 0 fails.
    pub fn licenses_for(
        &self,
        audience: Option<Audience>,
    ) -> impl Iterator<Item = &AllowedLicense> {
        let addition: &[AllowedLicense] = match audience {
            Some(Audience::Internal) => &self.internal_licenses,
            Some(Audience::Public | Audience::Customer) | None => &[],
        };
        self.licenses.iter().chain(addition)
    }

    /// Each kind of advisory, by the code cargo-deny gives it, with its
    /// severity.
    #[must_use]
    pub fn severities(&self) -> [(&'static str, Severity); 4] {
        [
            ("vulnerability", self.vulnerability),
            ("yanked", self.yanked),
            ("unmaintained", self.unmaintained),
            ("unsound", self.unsound),
        ]
    }

    /// The options of `cargo deny check` that give each kind of advisory its
    /// severity, that name every ignored advisory in the log, and that make an
    /// index of a registry cargo-deny cannot read an error
    /// ([`INDEX_FAILURE`]). cargo-deny lets the call set it, and for an
    /// unmaintained or unsound package only the call can make it a warning.
    ///
    /// A vulnerability, an unmaintained and an unsound package are errors to
    /// cargo-deny by themselves, so an error among them gets no option: the
    /// option would win over the exception of an ignored advisory, which
    /// cargo-deny turns into a note, and fail the check all the same.
    #[must_use]
    pub fn levels(&self) -> Vec<String> {
        self.severities()
            .into_iter()
            .filter(|(code, severity)| {
                *severity != Severity::Error || !ADVISORY_KINDS.contains(code)
            })
            .chain([
                (INDEX_FAILURE, Severity::Error),
                (ADVISORY_IGNORED, Severity::Warning),
            ])
            .flat_map(|(code, severity)| [severity.option().to_owned(), code.to_owned()])
            .collect()
    }
}

/// A licence the policy allows, with the reason it is allowed.
///
/// One rule decides each layer. A licence stands in the base when it is
/// permissive, asking for no more than keeping a notice and putting no
/// condition on the code that uses it, and in the addition for `internal`
/// when it is weak copyleft, which takes effect only once the software is
/// passed on; in either, a package in the dependencies of a repository of the
/// organization, whether it calls the pipeline yet or not, offers no other
/// licence the layers allow there. The reason names that package; an entry
/// without one does not read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowedLicense {
    /// The licence, as an SPDX name.
    pub name: String,
    /// Why it is allowed.
    pub reason: Reason,
}

/// A repository's exceptions to the policy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Exceptions {
    /// The advisories ignored, `[[advisory]]`.
    pub advisories: Vec<Advisory>,
    /// The packages whose licence is excepted, `[[license]]`.
    pub licenses: Vec<License>,
    /// The packages whose licence is clarified, `[[clarify]]`.
    pub clarifications: Vec<Clarification>,
}

/// An advisory the check ignores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advisory {
    /// Its ID, such as `RUSTSEC-2021-0003`.
    pub id: String,
    /// Why.
    pub reason: Reason,
}

/// A package that may stand under licences beside the policy's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct License {
    /// The package, `name` or `name@version`.
    pub package: String,
    /// The licences allowed for it, as SPDX names.
    pub allow: Vec<String>,
    /// Why.
    pub reason: Reason,
}

/// A package whose licence the check takes as written here, as long as its
/// licence files are the ones named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clarification {
    /// The package, `name` or `name@version`.
    pub package: String,
    /// The licence it stands under, as an SPDX expression.
    pub expression: String,
    /// The files its licence is read from, each with the hash cargo-deny
    /// gives its text.
    pub files: Vec<LicenseFile>,
    /// Why.
    pub reason: Reason,
}

/// A licence file of a package, from the package's root.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LicenseFile {
    /// Its path in the package.
    pub path: String,
    /// The hash of its text, as cargo-deny computes it.
    pub hash: u32,
}

/// `[[advisory]]` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvisoryEntry {
    id: String,
    reason: Option<String>,
}

/// `[[license]]` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LicenseEntry {
    package: String,
    allow: Vec<String>,
    reason: Option<String>,
}

/// `[[clarify]]` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClarifyEntry {
    package: String,
    expression: String,
    files: Vec<LicenseFile>,
    reason: Option<String>,
}

/// The entries of one kind in a file of exceptions, each read as `T` or as
/// why it does not read. `kind` is the key, such as `advisory`.
fn entries<T: for<'de> Deserialize<'de>>(
    kind: &str,
    value: &Toml,
    reasons: &mut Vec<String>,
) -> Vec<T> {
    let Some(items) = value.as_array() else {
        reasons.push(format!(
            "`{kind}` is a list of tables, written `[[{kind}]]`"
        ));
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            item.clone()
                .try_into::<T>()
                .map_err(|error| {
                    reasons.push(format!(
                        "`[[{kind}]]` number {}: {}",
                        index + 1,
                        error.message()
                    ));
                })
                .ok()
        })
        .collect()
}

/// The reason of an exception, or why it has none: `what` names the
/// exception.
fn reason_of(what: &str, reason: Option<&str>, reasons: &mut Vec<String>) -> Option<Reason> {
    let Some(written) = reason else {
        reasons.push(format!(
            "{what} has no `reason`: an exception holds only with one"
        ));
        return None;
    };
    Reason::new(written)
        .map_err(|error| reasons.push(format!("{what}: {error}")))
        .ok()
}

impl Exceptions {
    /// Reads a repository's file of exceptions, or every reason it holds
    /// none: the file is no TOML, a key would change the policy, a key is not
    /// one the Rust check knows, or an exception has no reason. Each reason
    /// names its key or its exception.
    ///
    /// # Errors
    ///
    /// Every reason, in the order of the file.
    pub fn read(text: &str) -> Result<Self, Vec<String>> {
        let table: Table =
            toml::from_str(text).map_err(|error| vec![format!("is no TOML: {error}")])?;
        let mut reasons = Vec::new();
        let mut exceptions = Self::default();
        for (key, value) in &table {
            match key.as_str() {
                "advisory" => {
                    for entry in entries::<AdvisoryEntry>(key, value, &mut reasons) {
                        let what = format!("the exception for the advisory {}", entry.id);
                        if let Some(reason) =
                            reason_of(&what, entry.reason.as_deref(), &mut reasons)
                        {
                            exceptions.advisories.push(Advisory {
                                id: entry.id,
                                reason,
                            });
                        }
                    }
                }
                "license" => {
                    for entry in entries::<LicenseEntry>(key, value, &mut reasons) {
                        let what = format!("the exception for the licence of {}", entry.package);
                        if let Some(reason) =
                            reason_of(&what, entry.reason.as_deref(), &mut reasons)
                        {
                            exceptions.licenses.push(License {
                                package: entry.package,
                                allow: entry.allow,
                                reason,
                            });
                        }
                    }
                }
                "clarify" => {
                    for entry in entries::<ClarifyEntry>(key, value, &mut reasons) {
                        let what = format!("the clarification of the licence of {}", entry.package);
                        if let Some(reason) =
                            reason_of(&what, entry.reason.as_deref(), &mut reasons)
                        {
                            exceptions.clarifications.push(Clarification {
                                package: entry.package,
                                expression: entry.expression,
                                files: entry.files,
                                reason,
                            });
                        }
                    }
                }
                other if POLICY_KEYS.contains(&other) => reasons.push(format!(
                    "`{other}` would change the policy, which the pipeline holds for every \
                     repository; the file holds exceptions only: `[[advisory]]`, `[[license]]` \
                     and `[[clarify]]`, each with a reason"
                )),
                other => reasons.push(format!(
                    "`{other}` is not a key the Rust check knows; the file holds `[[advisory]]`, \
                     `[[license]]` and `[[clarify]]`, each with a reason"
                )),
            }
        }
        if reasons.is_empty() {
            Ok(exceptions)
        } else {
            Err(reasons)
        }
    }

    /// Each exception, with its reason, as it stands in `file`, the file of
    /// exceptions, for the list of phase 0.
    #[must_use]
    pub fn excepted(&self, file: &str) -> Vec<Exception> {
        let exception = |what: String, reason: &Reason| Exception {
            file: file.to_owned(),
            line: None,
            what,
            reason: reason.as_str().to_owned(),
        };
        let advisories = self.advisories.iter().map(|advisory| {
            exception(
                format!("the advisory {} is ignored", advisory.id),
                &advisory.reason,
            )
        });
        let licenses = self.licenses.iter().map(|license| {
            exception(
                format!(
                    "{} may stand under {} as well",
                    license.package,
                    license.allow.join(", ")
                ),
                &license.reason,
            )
        });
        let clarifications = self.clarifications.iter().map(|clarification| {
            exception(
                format!(
                    "{} is taken to stand under {}",
                    clarification.package, clarification.expression
                ),
                &clarification.reason,
            )
        });
        advisories.chain(licenses).chain(clarifications).collect()
    }

    /// The clarifications that name no package of the workspace's lockfile,
    /// whose text is `lockfile`: each excepts nothing. A package is named as
    /// cargo-deny reads it: `name` for every version, `name@version` for that
    /// version alone, `name:requirement` for the versions the requirement of
    /// Cargo matches. A lockfile that does not read, and a version or a
    /// requirement that does not, are left to cargo-deny, which refuses them
    /// itself.
    #[cfg(feature = "program")]
    #[must_use]
    pub fn unmatched_clarifications(&self, lockfile: &str) -> Vec<&Clarification> {
        let Ok(lock) = lockfile.parse::<Table>() else {
            return Vec::new();
        };
        let packages: Vec<(&str, &str)> = lock
            .get("package")
            .and_then(Toml::as_array)
            .map(|packages| {
                packages
                    .iter()
                    .filter_map(|package| {
                        Some((
                            package.get("name")?.as_str()?,
                            package.get("version")?.as_str()?,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.clarifications
            .iter()
            .filter(|clarification| {
                !packages
                    .iter()
                    .any(|&(name, version)| names_package(&clarification.package, name, version))
            })
            .collect()
    }
}

/// Whether `spec`, as cargo-deny reads the name of a package, names the
/// package `name` at `version`. A version or a requirement that does not read
/// names every version, so that no finding stands on what cargo-deny refuses.
#[cfg(feature = "program")]
fn names_package(spec: &str, name: &str, version: &str) -> bool {
    let (wanted, requirement) = match spec.split_once('@') {
        Some((wanted, exact)) => (wanted, format!("={exact}")),
        None => match spec.split_once(':') {
            Some((wanted, requirement)) => (wanted, requirement.to_owned()),
            None => return spec == name,
        },
    };
    if wanted != name {
        return false;
    }
    match (
        semver::VersionReq::parse(&requirement),
        semver::Version::parse(version),
    ) {
        (Ok(requirement), Ok(version)) => requirement.matches(&version),
        _ => true,
    }
}

/// The file of exceptions among the files Git tracks: the one at the root of
/// the repository that the register names for [`PROGRAM`].
#[must_use]
pub fn exceptions_file<'a>(
    tracked: &[&'a RelativePath],
    register: &Register,
) -> Option<&'a RelativePath> {
    let (name, program) = ProgramName::new(PROGRAM)
        .ok()
        .and_then(|name| register.program.get_key_value(&name))?;
    linter_config::locate(tracked, &|_| true, name, program).file
}

/// The exceptions of the repository's file of exceptions, for the list of
/// phase 0: none when no unit runs the Rust check, which alone reads the file,
/// and none when the file does not read, which the Rust check reports.
#[must_use]
pub fn excepted(analysis: &Analysis, register: &Register, read: &Read<'_>) -> Vec<Exception> {
    let checked = analysis.units.iter().any(|unit| {
        unit.pipeline
            .checks
            .iter()
            .any(|check| check.as_str() == CHECK)
    });
    if !checked {
        return Vec::new();
    }
    let files = analysis.tree.files();
    let tracked: Vec<&RelativePath> = files.iter().map(|(node, _)| &node.path).collect();
    let Some(file) = exceptions_file(&tracked, register) else {
        return Vec::new();
    };
    read(file)
        .ok()
        .and_then(|text| Exceptions::read(&text).ok())
        .map(|exceptions| exceptions.excepted(&file.to_string()))
        .unwrap_or_default()
}

/// A string as a value of TOML.
fn text(value: &str) -> Toml {
    Toml::String(value.to_owned())
}

/// Strings as a list of TOML.
fn texts(values: &[String]) -> Toml {
    Toml::Array(values.iter().map(|value| text(value)).collect())
}

/// A table of TOML from its entries.
fn table<const N: usize>(entries: [(&str, Toml); N]) -> Table {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

/// The configuration the Rust check hands cargo-deny, written from the
/// policy, the audience the repository declares and its exceptions, as TOML.
///
/// Sources: only the policy's registries, every other registry and every git
/// source an error. Licences: those the policy allows for the audience
/// ([`Policy::licenses_for`]), for every dependency, one only
/// tests, examples or benchmarks use as well; a package unpublished from the
/// workspace not judged, an allowed licence no package uses no finding; the
/// exceptions and clarifications of the repository. Advisories: an
/// unmaintained or unsound package counts wherever it stands in the graph,
/// and the ignored advisories with their reasons. How each kind of advisory
/// counts the call sets ([`Policy::levels`]).
#[must_use]
pub fn configuration(
    policy: &Policy,
    audience: Option<Audience>,
    exceptions: &Exceptions,
) -> String {
    let ignore = exceptions
        .advisories
        .iter()
        .map(|advisory| {
            Toml::Table(table([
                ("id", text(&advisory.id)),
                ("reason", text(advisory.reason.as_str())),
            ]))
        })
        .collect();
    let excepted = exceptions
        .licenses
        .iter()
        .map(|license| {
            Toml::Table(table([
                ("crate", text(&license.package)),
                ("allow", texts(&license.allow)),
            ]))
        })
        .collect();
    let clarify = exceptions
        .clarifications
        .iter()
        .map(|clarification| {
            let files = clarification
                .files
                .iter()
                .map(|file| {
                    Toml::Table(table([
                        ("path", text(&file.path)),
                        ("hash", Toml::Integer(i64::from(file.hash))),
                    ]))
                })
                .collect();
            Toml::Table(table([
                ("crate", text(&clarification.package)),
                ("expression", text(&clarification.expression)),
                ("license-files", Toml::Array(files)),
            ]))
        })
        .collect();
    let configuration = table([
        (
            "advisories",
            Toml::Table(table([
                ("unmaintained", text("all")),
                ("unsound", text("all")),
                ("ignore", Toml::Array(ignore)),
            ])),
        ),
        (
            "licenses",
            Toml::Table(table([
                (
                    "allow",
                    Toml::Array(
                        policy
                            .licenses_for(audience)
                            .map(|license| text(&license.name))
                            .collect(),
                    ),
                ),
                ("include-dev", Toml::Boolean(true)),
                (
                    "private",
                    Toml::Table(table([("ignore", Toml::Boolean(true))])),
                ),
                ("unused-allowed-license", text("allow")),
                ("exceptions", Toml::Array(excepted)),
                ("clarify", Toml::Array(clarify)),
            ])),
        ),
        (
            "sources",
            Toml::Table(table([
                ("unknown-registry", text("deny")),
                ("unknown-git", text("deny")),
                ("allow-registry", texts(&policy.registries)),
            ])),
        ),
    ]);
    configuration.to_string()
}

/// The way out of an exception of `file`, the file of exceptions, that
/// excepts nothing for one unit. The file holds the exceptions of every unit
/// that runs the Rust check, and the job of one unit knows only its own, so
/// the entry goes only where no other unit needs it.
#[must_use]
pub fn unless_needed(file: &str) -> String {
    format!("Remove it from `{file}` if no other unit that runs the Rust check needs it")
}

/// One line cargo-deny printed, as the check reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reported {
    /// A finding that fails the check.
    Error(String),
    /// A finding that fails nothing.
    Warning(String),
    /// An exception of the repository's file of exceptions that excepts
    /// nothing: a finding on that file that fails nothing, as cargo-deny
    /// makes it.
    Pointless(String),
    /// Text for the log.
    Text(String),
}

/// What an exception that excepts nothing for the unit is reported as, when
/// `code` says that `span` names one.
fn pointless(code: &str, span: &str, file: &str, unit: &str) -> Option<String> {
    match code {
        "advisory-not-detected" => Some(format!(
            "the advisory {span} is ignored, and no package of the unit at `{unit}` carries \
             it, so the exception excepts nothing there. {}",
            unless_needed(file)
        )),
        "license-exception-not-encountered" => Some(format!(
            "the exception for the licence of {span} excepts nothing for the unit at \
             `{unit}`: no package it names there stands under a licence that only the exception \
             allows. {}",
            unless_needed(file)
        )),
        _ => None,
    }
}

/// What a line cargo-deny printed with `--format json` means, with the way
/// out of a finding: `file` is the repository's file of exceptions, and
/// `registries` the ones the policy allows. A diagnostic that is an error or
/// a warning is a finding that names the package and its version; any other
/// line is text: a note or a help, a line of its log, and a line that is no
/// JSON, as it stands. An exception that excepts nothing for the workspace
/// of `unit`, an advisory ignored that no package of it carries or an
/// exception to a licence that no package of it needs, is
/// [`Reported::Pointless`], with the way out ([`unless_needed`]). The
/// diagnostic of an advisory in `ignored`, the ones the file excepts, is text
/// whatever its severity: an option of the call that makes its kind a warning
/// wins over the exception in cargo-deny.
#[must_use]
pub fn reported(
    line: &str,
    file: &str,
    unit: &str,
    registries: &[String],
    ignored: &[Advisory],
) -> Reported {
    let Ok(object) = serde_json::from_str::<Value>(line) else {
        return Reported::Text(line.to_owned());
    };
    let fields = &object["fields"];
    let message = fields["message"].as_str().unwrap_or_default();
    if object["type"] != "diagnostic" {
        return Reported::Text(if message.is_empty() {
            line.to_owned()
        } else {
            message.trim_end().to_owned()
        });
    }
    let code = fields["code"].as_str().unwrap_or_default();
    let krate = &fields["graphs"][0]["Krate"];
    let package = match (krate["name"].as_str(), krate["version"].as_str()) {
        (Some(name), Some(version)) => format!("{name} {version}"),
        _ => String::new(),
    };
    let spans: Vec<&str> = fields["labels"]
        .as_array()
        .map(|labels| {
            labels
                .iter()
                .filter(|label| {
                    label["message"]
                        .as_str()
                        .is_some_and(|said| said.starts_with("rejected"))
                })
                .filter_map(|label| label["span"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let first_span = fields["labels"][0]["span"].as_str().unwrap_or_default();
    if let Some(text) = pointless(code, first_span, file, unit) {
        return Reported::Pointless(text);
    }
    let advisory = fields["advisory"]["id"].as_str().unwrap_or_default();
    if ADVISORY_KINDS.contains(&code) && ignored.iter().any(|entry| entry.id == advisory) {
        return Reported::Text(format!(
            "{package}: the advisory {advisory}, {message} ({code}), is ignored in `{file}`"
        ));
    }
    if code == ADVISORY_IGNORED {
        return Reported::Text(format!(
            "{package}: the advisory {first_span} is ignored in `{file}`"
        ));
    }
    let text = match code {
        "patched" => format!(
            "{package}: the advisory {first_span}, ignored in `{file}`, is fixed in a version the \
             requirements allow: update the package and remove the exception"
        ),
        "vulnerability" | "unmaintained" | "unsound" | "notice" => format!(
            "{package}: the advisory {advisory}, {message} ({code}): raise or replace the \
             package, or ignore the advisory in `{file}` with a reason"
        ),
        "yanked" => format!(
            "{package} is yanked from its registry: raise the package to a version that is not \
             yanked"
        ),
        INDEX_FAILURE => format!(
            "{package}: the index of its registry could not be read, so whether the version is \
             yanked is not checked ({message}): run the check again once the registry can be \
             reached"
        ),
        "rejected" => format!(
            "{package} stands under {}, which the policy does not allow: raise or replace the \
             package, or except its licence in `{file}` with a reason",
            if spans.is_empty() {
                "a licence".to_owned()
            } else {
                spans.join(", ")
            }
        ),
        "source-not-allowed" => format!(
            "{package} comes from {first_span}, and the policy allows only {}: take the package \
             from there",
            registries.join(", ")
        ),
        _ if package.is_empty() => format!("{message} ({code})"),
        _ => format!("{package}: {message} ({code})"),
    };
    match fields["severity"].as_str() {
        Some("error") => Reported::Error(text),
        Some("warning") => Reported::Warning(text),
        _ => Reported::Text(text),
    }
}
