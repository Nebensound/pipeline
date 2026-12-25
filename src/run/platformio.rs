//! The `PlatformIO` check: every `platformio.ini` passes the lint of
//! `PlatformIO` Core, `platformio project config --lint`.
//!
//! The file decides what the build compiles, and `PlatformIO` passes over much
//! that is wrong in it: an option it does not know, such as `lib_dep` in place
//! of `lib_deps`, is dropped without a word when it builds. The lint names it,
//! as a warning, and a warning fails the check as an error does.
//!
//! The lint reads the configuration alone, with the files `extra_configs`
//! names: it fetches nothing and starts no script of the project, so the check
//! is a reading one. Whether a board or a library exists shows only when the
//! firmware is built.
//!
//! `PlatformIO` ends with 0 whatever the lint finds, so its exit status decides
//! nothing on its own: the check reads the result. With `--json-output` that
//! is, against its name, a dictionary the way Python writes it ([`literal`]).
//! Without the flag it is a table whose columns are not marked, below what
//! `PlatformIO` tells whoever starts it for the first time.
//!
//! `PlatformIO` gets none of its own variables from the computer
//! ([`steers`]) and a folder of its own for its settings, which is thrown away
//! with the run.

use std::ffi::OsString;
use std::path::Path;

use serde::Deserialize;

use super::Session;
use crate::build::platformio::steers;

/// The name the register gives `PlatformIO` Core.
pub const NAME: &str = "platformio";

/// The file name of a project's configuration.
pub const FILE: &str = "platformio.ini";

/// The arguments of the lint of the project in the folder `project`.
#[must_use]
pub fn arguments(project: &Path) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = ["project", "config", "--lint", "--json-output"]
        .into_iter()
        .map(OsString::from)
        .collect();
    arguments.push("--project-dir".into());
    arguments.push(project.as_os_str().to_owned());
    arguments
}

/// What the lint gives.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Lint {
    /// What stops `PlatformIO` from reading the configuration.
    pub errors: Vec<Fault>,
    /// What it passes over.
    pub warnings: Vec<String>,
}

/// An error of the lint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Fault {
    /// What it says.
    pub message: String,
    /// The file it is in, as `PlatformIO` opened it, when it names one.
    pub source: Option<String>,
    /// The line, when it names one.
    pub lineno: Option<u64>,
}

/// The text of a Python literal of dictionaries, lists, strings and numbers as
/// JSON: the strings, which Python writes in single quotes or, where one holds
/// a single quote, in double ones, are written anew. Everything else stays as
/// it is, and what Python writes in another way than JSON does not read.
#[must_use]
pub fn literal(text: &str) -> String {
    let mut json = String::new();
    let mut rest = text.chars();
    while let Some(sign) = rest.next() {
        if !matches!(sign, '\'' | '"') {
            json.push(sign);
            continue;
        }
        let mut string = String::new();
        while let Some(inner) = rest.next().filter(|inner| *inner != sign) {
            string.push(if inner == '\\' {
                escaped(&mut rest)
            } else {
                inner
            });
        }
        json.push_str(&serde_json::Value::from(string).to_string());
    }
    json
}

/// The character behind a backslash in a string of Python.
fn escaped(rest: &mut std::str::Chars<'_>) -> char {
    let digits = match rest.next() {
        Some('n') => return '\n',
        Some('r') => return '\r',
        Some('t') => return '\t',
        Some('x') => 2,
        Some('u') => 4,
        Some('U') => 8,
        other => return other.unwrap_or_default(),
    };
    let number: String = rest.by_ref().take(digits).collect();
    u32::from_str_radix(&number, 16)
        .ok()
        .and_then(char::from_u32)
        .unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// A finding of the lint, as it is reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reported {
    /// The file it is in, from the repository root.
    pub file: String,
    /// The line, when `PlatformIO` names one.
    pub line: Option<String>,
    /// What it says.
    pub message: String,
}

/// The path from the repository root of a file `PlatformIO` names: `source`,
/// from the project's folder `folder` or whole, where the root starts it with
/// `below`; [`None`] when the file lies outside the repository.
fn within(below: &str, folder: &str, source: &str) -> Option<String> {
    let whole = source
        .strip_prefix(below)
        .map_or_else(|| format!("{folder}{source}"), str::to_owned);
    let mut parts: Vec<&str> = Vec::new();
    for part in whole.split('/') {
        match part {
            // A path from the root of the computer: the empty part stands
            // before its first slash.
            "" => return None,
            "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The findings of a lint of `file`, a path from the repository root `root`:
/// every error, at the file and the line it names, then every warning. An
/// error in a file outside the repository, which `extra_configs` can name,
/// stands at the project's file. Text `PlatformIO` breaks into lines stands on
/// one.
#[must_use]
pub fn findings(lint: &Lint, root: &Path, file: &str) -> Vec<Reported> {
    let below = format!("{}/", root.display());
    let said = |text: &str| {
        text.replace(&below, "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let folder = file.strip_suffix(FILE).unwrap_or_default();
    let mut found: Vec<Reported> = lint
        .errors
        .iter()
        .map(|error| {
            let message = said(&error.message);
            let number = error.lineno.map(|line| line.to_string());
            let Some(source) = &error.source else {
                return Reported {
                    file: file.to_owned(),
                    line: number,
                    message,
                };
            };
            match within(&below, folder, source) {
                Some(file) => Reported {
                    file,
                    line: number,
                    message,
                },
                None => Reported {
                    file: file.to_owned(),
                    line: None,
                    message: format!("in {source}, outside the repository: {message}"),
                },
            }
        })
        .collect();
    found.extend(lint.warnings.iter().map(|warning| Reported {
        file: file.to_owned(),
        line: None,
        message: format!(
            "{} (a warning of PlatformIO, which fails the check as an error does)",
            said(warning)
        ),
    }));
    found
}

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    let Some(platformio) = session.tool(NAME, false) else {
        return false;
    };
    let Some(temp) = session.folder(|_| Vec::new()) else {
        return false;
    };
    let mut passed = true;
    for file in session.files.clone() {
        // PlatformIO takes a folder and reads the one name in it.
        let Some(folder) = file
            .strip_suffix(FILE)
            .filter(|folder| folder.is_empty() || folder.ends_with('/'))
        else {
            session.log.error(
                Some(&file),
                None,
                "PlatformIO checks the configuration of a project only under the name \
                 platformio.ini; a file that one names in extra_configs is checked with it, so \
                 exclude this one with that reason",
            );
            passed = false;
            continue;
        };
        // One behind a link is not read, as in every other check.
        if session.contents(&file).is_none() {
            passed = false;
            continue;
        }
        session
            .log
            .command(&format!("platformio project config --lint ({file})"));
        let project = session.context.root.join(folder);
        let mut command = session.command(&platformio.executable, &platformio.search_path);
        // Not started in the project's folder: PlatformIO reads the
        // configuration there before any command, and one that does not parse
        // ends it with a message and no result of the lint.
        command
            .env_clear()
            .envs(std::env::vars_os().filter(|(name, _)| !steers(name)))
            .env("PATH", &platformio.search_path)
            .current_dir(&temp)
            .args(arguments(&project))
            .env("PLATFORMIO_CORE_DIR", &temp)
            .env("PLATFORMIO_SETTING_ENABLE_TELEMETRY", "No")
            .env("PLATFORMIO_DISABLE_UPGRADE_CHECK", "true")
            .env("PLATFORMIO_NO_ANSI", "true");
        let Some(output) = session.output(command, "PlatformIO") else {
            return false;
        };
        let printed = String::from_utf8_lossy(&output.stdout);
        session.log.lines(&printed);
        session.log.lines(&String::from_utf8_lossy(&output.stderr));
        let lint = serde_json::from_str::<Lint>(&literal(&printed))
            .ok()
            .filter(|_| output.status.success());
        let Some(lint) = lint else {
            session.log.error(
                Some(&file),
                None,
                &format!(
                    "PlatformIO ended {} without a result of its lint that reads, so the file is \
                     not checked; its output stands in the log",
                    super::ended(output.status)
                ),
            );
            passed = false;
            continue;
        };
        for finding in findings(&lint, session.context.root, &file) {
            let position = finding.line.as_deref().map(|line| (line, None));
            session
                .log
                .error(Some(&finding.file), position, &finding.message);
            passed = false;
        }
    }
    passed
}
