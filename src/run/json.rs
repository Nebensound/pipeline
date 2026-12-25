//! The JSON check: every `.json`, `.jsonc` and `.geojson` file parses and is
//! formatted the way Prettier writes it; every JSON lockfile parses, and so
//! does `.prettierrc.json5`, which is formatted as well. The files Visual
//! Studio Code keeps in `.vscode` ([`vscode`]) are read with comments, as the
//! editor reads them, and those `PlatformIO` writes in the project of a unit
//! that builds with it are held to its layout instead of Prettier's. A file that names its schema
//! by a string `$schema` at its top level matches that one, and every file
//! matches each schema the declaration assigns to it ([`schemas`]), unless it
//! is a linter's configuration.
//!
//! Whether a file parses, and whether it matches its schema, is the tool's
//! own judgement: `serde_json` reads
//! strict JSON and `jsonc-parser` JSON with comments, and JSON5 as the tool's
//! reader of Prettier's configuration reads it, both linked into the tool.
//! Only the format check starts a program, Prettier.

use std::sync::Arc;

use jsonc_parser::ParseOptions;
use serde::de::IgnoredAny;
use serde_json::Value;

use super::schemas::{self, Schemas};
use super::{BOM, Session, Tool, has_extension, is_lockfile};
use crate::linter_config::prettier::JSON5;
use crate::nesting::{self, Unread};
use crate::vscode;

/// What the JSONC parser accepts beyond strict JSON, as jsonc.org defines
/// JSONC: `//` and `/* */` comments, and trailing commas, which the
/// specification lets a parser accept and which Prettier writes into every
/// multi-line `.jsonc` file. Everything else the parser can be asked to take
/// is refused: unquoted keys, single quotes, missing commas, hexadecimal
/// numbers, a leading `+`, a bare decimal point, `NaN` and `Infinity`, and the
/// escapes of JSON5. Prettier's own parser would take all of them, so it
/// cannot be the judge.
pub const JSONC: ParseOptions = ParseOptions {
    allow_comments: true,
    allow_trailing_commas: true,
    allow_loose_object_property_names: false,
    allow_missing_commas: false,
    allow_single_quoted_strings: false,
    allow_hexadecimal_numbers: false,
    allow_unary_plus_numbers: false,
    allow_bare_decimal_point_numbers: false,
    allow_non_finite_numbers: false,
    allow_extended_string_escapes: false,
};

/// Runs the check; whether it found nothing.
pub(super) fn run(session: &mut Session<'_, '_, '_>) -> bool {
    // A missing program is named and fails the check, and the parsing, which
    // needs none, still runs, so that one run reports every finding.
    let prettier = session.tool("prettier", false);
    let files = session.files.clone();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    // Each part runs even when one before it failed, so that one run reports
    // every broken and every unformatted file at once.
    let parsed = parsed(session, &files);
    let formatted = prettier.is_some_and(|prettier| formatted(session, &prettier, &files));
    parsed && formatted
}

/// Every file parses: strict JSON, JSONC for a `.jsonc` file and those of
/// `.vscode` ([`vscode::is_file`]), or JSON5 for a `.json5` file. A finding names
/// the file, and the line and column where the parser stopped.
///
/// A file that parses is held to the layout of `PlatformIO` where that writes
/// it ([`vscode::is_of_platformio`]), and against the schema it names.
fn parsed(session: &mut Session<'_, '_, '_>, files: &[&str]) -> bool {
    let mut passed = true;
    let mut commented = 0;
    // The schema files of the repository, collected the first time a file
    // needs them.
    let mut schemas = None;
    for file in files {
        let jsonc = has_extension(file, "jsonc") || vscode::is_file(file);
        commented += usize::from(jsonc);
        let Some(bytes) = session.contents(file) else {
            passed = false;
            continue;
        };
        let finding = if jsonc {
            commented_finding(&bytes)
        } else if has_extension(file, "json5") {
            json5_finding(&bytes)
        } else {
            strict_finding(&bytes)
        };
        if let Some(finding) = finding {
            session.finding(file, &finding);
            passed = false;
            continue;
        }
        if vscode::is_of_platformio(session.context.units, file) {
            passed &= laid_out(session, file, &bytes);
        }
        if !schemas::is_configuration(session.context.register, file) {
            passed &= held(session, &mut schemas, file, &bytes);
        }
    }
    session.log.line(&format!(
        "{} file(s) parsed, {commented} of them as JSONC.",
        files.len()
    ));
    passed
}

/// A file that parses against the layout `PlatformIO` writes: whether it has
/// it. The finding stands at the first line that departs from it.
fn laid_out(session: &mut Session<'_, '_, '_>, file: &str, bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let Some(line) = vscode::departs_from_platformio(text.trim_start_matches(BOM)) else {
        return true;
    };
    session.finding(
        file,
        &super::Finding {
            position: Some((line, 1)),
            message: "not laid out the way PlatformIO writes it: four spaces for each level, and \
                      every entry of an object or a list on a line of its own"
                .to_owned(),
        },
    );
    false
}

/// A file that parses against the schema it names and every schema the
/// declaration assigns to it: whether it passed. A file nothing assigns a
/// schema to whose text cannot hold a `$schema` ([`schemas::may_name`]) is
/// not parsed again, such as a large lockfile.
fn held(
    session: &mut Session<'_, '_, '_>,
    schemas: &mut Option<Arc<Schemas>>,
    file: &str,
    bytes: &[u8],
) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let assigned = schemas::assigned(session.context.assigned, session.context.register, file);
    if assigned.is_empty() && !schemas::may_name(&text) {
        return true;
    }
    let document = schemas::json_document(text.trim_start_matches(BOM));
    let reference = document
        .value
        .get("$schema")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if reference.is_none() && assigned.is_empty() {
        return true;
    }
    let schemas = match schemas {
        Some(schemas) => Arc::clone(schemas),
        None => Arc::clone(schemas.insert(schemas::collect(session))),
    };
    schemas::report(
        session,
        &schemas,
        file,
        (reference.as_deref(), &assigned),
        &[document],
    )
}

/// Strict JSON: no comments, no trailing commas, and exactly one value. An
/// empty file holds none, and two values one after the other are no JSON
/// document either. [`None`] when the file is that.
///
/// The reader reads the file in a loop of its own, without its limit on
/// nesting, so a file it reads is then counted ([`nesting::json`]): one that
/// opens [`nesting::LIMIT`] collections inside one another is that finding,
/// at the place of the last. A file it stops at is its error, wherever in
/// the file that lies.
#[must_use]
pub fn strict_finding(bytes: &[u8]) -> Option<super::Finding> {
    let bytes = bytes.strip_prefix(BOM.as_bytes()).unwrap_or(bytes);
    let mut values = 0;
    for value in serde_json::Deserializer::from_slice(bytes).into_iter::<IgnoredAny>() {
        if let Err(error) = value {
            // The error says where on its own; the finding says it apart.
            let message = error.to_string();
            let place = format!(" at line {} column {}", error.line(), error.column());
            let message = message.strip_suffix(&place).unwrap_or(&message);
            return Some(super::Finding {
                position: Some((error.line(), error.column())),
                message: format!("not valid JSON: {message}"),
            });
        }
        values += 1;
    }
    if values != 1 {
        return Some(super::Finding {
            position: None,
            message: format!(
                "not valid JSON: the file holds {values} values, a JSON document is exactly one"
            ),
        });
    }
    nesting::json(bytes).err().map(|deep| super::Finding {
        position: Some((deep.line, deep.column)),
        message: nesting::refused(),
    })
}

/// JSONC, as [`JSONC`] reads it, holding exactly one value. [`None`] when the
/// file is that.
#[must_use]
pub fn commented_finding(bytes: &[u8]) -> Option<super::Finding> {
    lenient_finding(bytes, &JSONC, "JSONC")
}

/// JSON5, as the tool's reader of Prettier's configuration reads it, holding
/// exactly one value. [`None`] when the file is that.
#[must_use]
pub fn json5_finding(bytes: &[u8]) -> Option<super::Finding> {
    lenient_finding(bytes, &JSON5, "JSON5")
}

/// The `format` that `options` read, holding exactly one value. [`None`] when
/// the file is that. A file that opens [`nesting::LIMIT`] collections inside
/// one another is that finding, at the place of the last; one the parser
/// cannot read for another reason gets the parser's error, wherever it lies,
/// unless the parser stops at its own limit first ([`nesting::read_jsonc`]).
fn lenient_finding(bytes: &[u8], options: &ParseOptions, format: &str) -> Option<super::Finding> {
    let text = match super::utf8(bytes, format) {
        Ok(text) => text,
        Err(finding) => return Some(finding),
    };
    match nesting::read_jsonc(text, options) {
        Ok(Some(_)) => None,
        Ok(None) => Some(super::Finding {
            position: None,
            message: format!(
                "not valid {format}: the file holds no value, a {format} document is exactly one"
            ),
        }),
        Err(Unread::TooDeep(deep)) => Some(super::Finding {
            position: Some((deep.line, deep.column)),
            message: nesting::refused(),
        }),
        Err(Unread::Broken(error)) => Some(super::Finding {
            position: Some((error.line_display(), error.column_display())),
            message: format!("not valid {format}: {}", error.kind()),
        }),
    }
}

/// Formatted the way Prettier writes it, every file but a lockfile and those
/// `PlatformIO` writes ([`vscode::is_of_platformio`]): the tool that writes
/// them decides their layout, and writes it again.
fn formatted(session: &mut Session<'_, '_, '_>, prettier: &Tool, files: &[&str]) -> bool {
    let formatted: Vec<&str> = files
        .iter()
        .copied()
        .filter(|file| !is_lockfile(file) && !vscode::is_of_platformio(session.context.units, file))
        .collect();
    if formatted.is_empty() {
        session.log.line(
            "No file to format-check with Prettier: a lockfile and what PlatformIO writes keep \
             the layout of their tool.",
        );
        return true;
    }
    let Some(temp) = session.folder(|_| vec![("nothing-ignored".to_owned(), Some(Vec::new()))])
    else {
        return false;
    };
    session.prettier(prettier, &temp.join("nothing-ignored"), &formatted)
}
