//! The JSON check: every `.json`, `.jsonc` and `.geojson` file parses and is
//! formatted the way Prettier writes it; every JSON lockfile parses, and so
//! does `.prettierrc.json5`, which is formatted as well. A file that names its
//! schema by a string `$schema` at its top level matches that one
//! ([`schemas`]), unless it is a linter's configuration, and no two files
//! carry the same `$id`.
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

/// Every file parses: strict JSON, JSONC for a `.jsonc` file, or JSON5 for a
/// `.json5` file. A finding names the file, and the line and column where the
/// parser stopped.
///
/// A file that parses and names its schema is held against it, and one that
/// carries a `$id` is held to carrying it alone.
fn parsed(session: &mut Session<'_, '_, '_>, files: &[&str]) -> bool {
    let mut passed = true;
    let mut commented = 0;
    // The schema files of the repository, collected the first time a file
    // needs them.
    let mut schemas = None;
    for file in files {
        let jsonc = has_extension(file, "jsonc");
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
        } else if !schemas::is_configuration(session.context.register, file) {
            passed &= held(session, &mut schemas, file, &bytes);
        }
    }
    session.log.line(&format!(
        "{} file(s) parsed, {commented} of them as JSONC.",
        files.len()
    ));
    passed
}

/// A file that parses against the schema it names, and the finding that its
/// `$id` is another file's as well: whether it passed. A file that names no
/// schema and carries no `$id` needs no schema file, and one that does not
/// hold either key at all is not read again, such as a large lockfile.
fn held(
    session: &mut Session<'_, '_, '_>,
    schemas: &mut Option<Arc<Schemas>>,
    file: &str,
    bytes: &[u8],
) -> bool {
    let text = String::from_utf8_lossy(bytes);
    if !text.contains("\"$schema\"") && !text.contains("\"$id\"") {
        return true;
    }
    let document = schemas::json_document(text.trim_start_matches(BOM));
    let reference = document
        .value
        .get("$schema")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if reference.is_none() && document.value.get("$id").is_none() {
        return true;
    }
    let schemas = match schemas {
        Some(schemas) => Arc::clone(schemas),
        None => Arc::clone(schemas.insert(schemas::collect(session))),
    };
    let mut passed = true;
    if let Some(finding) = schemas.shared(file) {
        session.finding(file, &finding);
        passed = false;
    }
    if let Some(reference) = reference {
        passed &= schemas::report(session, &schemas, file, &reference, &[document]);
    }
    passed
}

/// Strict JSON: no comments, no trailing commas, and exactly one value. An
/// empty file holds none, and two values one after the other are no JSON
/// document either. [`None`] when the file is that.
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
    (values != 1).then(|| super::Finding {
        position: None,
        message: format!(
            "not valid JSON: the file holds {values} values, a JSON document is exactly one"
        ),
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
/// the file is that.
fn lenient_finding(bytes: &[u8], options: &ParseOptions, format: &str) -> Option<super::Finding> {
    let text = match super::utf8(bytes, format) {
        Ok(text) => text,
        Err(finding) => return Some(finding),
    };
    match jsonc_parser::parse_to_value(text, options) {
        Ok(Some(_)) => None,
        Ok(None) => Some(super::Finding {
            position: None,
            message: format!(
                "not valid {format}: the file holds no value, a {format} document is exactly one"
            ),
        }),
        Err(error) => Some(super::Finding {
            position: Some((error.line_display(), error.column_display())),
            message: format!("not valid {format}: {}", error.kind()),
        }),
    }
}

/// Formatted the way Prettier writes it, every file but a lockfile.
fn formatted(session: &mut Session<'_, '_, '_>, prettier: &Tool, files: &[&str]) -> bool {
    let formatted: Vec<&str> = files
        .iter()
        .copied()
        .filter(|file| !is_lockfile(file))
        .collect();
    if formatted.is_empty() {
        session
            .log
            .line("No file to format-check: lockfiles are parsed, not formatted.");
        return true;
    }
    let Some(temp) = session.folder(|_| vec![("nothing-ignored".to_owned(), Some(Vec::new()))])
    else {
        return false;
    };
    session.prettier(prettier, &temp.join("nothing-ignored"), &formatted)
}
