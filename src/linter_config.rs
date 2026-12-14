//! A repository's configuration of a linter, read in one place.
//!
//! A reading check starts no code of the repository, and a linter that looks
//! for its own configuration finds ways that load code: a configuration
//! written in JavaScript, a plugin, a module of rules, a configuration that
//! extends another. Refusing such files one by one would mean mirroring every
//! linter's loader. So a linter under this rule never looks for its
//! configuration: the tool reads it, here, and hands the linter what it
//! wrote. The rule is the same for every linter under it:
//!
//! 1. A repository's file is optional. Without one, the pipeline's default
//!    holds. With one, its rules are laid over the default's rule by rule, so
//!    the file names only what differs, and may also switch a rule of the
//!    default off or loosen it; the rules report shows every difference.
//! 2. One file per linter, at the root of the repository, under one of the
//!    names the register gives the program (`configuration`), in a format of
//!    data, so that an editor reads the same file. The first of those names
//!    that stands at the root is read ([`locate`]). A difference for a folder
//!    or a unit is written in that file, as a pattern.
//! 3. The tool carries over only what it knows: rules, options that are data,
//!    and differences by pattern. Everything else is an error by name: a key
//!    it does not know, a key that names code or another file, and a file it
//!    does not read ([`Unread`]): another of the names at the root, one of them
//!    in a folder below it, and one the register names as not read
//!    (`configuration-not-read`), such as a configuration in JavaScript,
//!    wherever it lies.
//!
//! What a linter's file holds and how it is handed over is the linter's own:
//! [`markdownlint`] is the first linter under the rule. The check reads
//! through it and hands the linter the result, the rules report shows the
//! same result ([`crate::rules`]), and phase 0 names every file that is not
//! read ([`findings`]), so what the report shows is what runs. [`prettier`]
//! is the second: every check that formats with Prettier reads through it and
//! hands Prettier the options of each file as flags. Prettier also reads
//! `.editorconfig`, so the tool reads the root's beside Prettier's own file
//! ([`editorconfig`]); Prettier has no default of the pipeline, so the rules
//! report shows nothing of it. [`stylelint`] is the third, in the CSS check:
//! the check hands Stylelint a configuration object the tool built, and every
//! package it loads by its place in the pinned install. [`clang_format`] is
//! the fourth, in the C and C++ check: the tool writes the keys it carries
//! over into a file of its own and hands clang-format that file by its place.
//!
//! The link check's configuration ([`crate::lychee_config`]) follows the same
//! shape and is older: lychee's `lychee.toml` is data by design and lychee
//! reads no other file of configuration once it is handed one, so it names
//! no file as not read, and it has no default of the pipeline to lay it over.
//!
//! A file `[[exclude]]` takes out is never named as not read: the exclusion
//! gives its reason. The one file at the root is read all the same, since it
//! configures the linter, whatever check judges the file itself.
//!
//! The tool reads a file as the linter would, keys in the order they are
//! written ([`Written`]): a linter that reads a configuration's keys in order,
//! as markdownlint does, lets a later key count over an earlier one, so the
//! tool hands the keys on in the order the repository wrote them and never
//! changes what the file means.
//!
//! The linters not named here still read their configuration themselves
//! (see `docs/principles.md`).
//!
//! Phase 0 names through [`findings`] one more kind of file that is not
//! read: the configuration of a program that no check starts any more
//! ([`crate::unread`]), such as a `.yamllint`. Such a program has left the
//! register, so its files cannot stand under `configuration-not-read`, which
//! names the files of a program the pipeline runs. Nothing runs that would
//! follow them, so each is a warning, not an error.

pub mod clang_format;
pub mod editorconfig;
pub mod markdownlint;
pub mod prettier;
pub mod stylelint;

use std::collections::BTreeSet;
use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use yaml_rust2::Yaml;

use crate::Analysis;
use crate::annotate::Coverage;
use crate::finding::{Finding, Rule};
use crate::ignored::Read;
use crate::names::ProgramName;
use crate::nesting;
use crate::path::RelativePath;
use crate::programs::Program;
use crate::register::Register;
use crate::rules::{self, Format};

/// A value of a linter's configuration as the file writes it: each mapping
/// keeps its keys in the order they are written. `serde_json`'s own
/// mapping sorts its keys, which would change what a file means to a linter
/// that reads the keys in order; the tool keeps `serde_json` as it is
/// everywhere else, so that the order of everything else it writes stays as
/// it is, and reads a linter's file into this type instead.
#[derive(Debug, Clone, PartialEq)]
pub enum Written {
    /// A mapping, its keys in the order written, each once: a key written
    /// twice keeps its first place and takes its last value, as JavaScript
    /// reads such a mapping.
    Mapping(Vec<(String, Written)>),
    /// A list.
    List(Vec<Written>),
    /// Text, a number, a boolean or null.
    Scalar(Value),
}

impl Written {
    /// The same value as `serde_json` holds it, the keys of every mapping
    /// within it sorted. For a value whose keys are looked up by name, such
    /// as the options of one rule, the order carries no meaning.
    #[must_use]
    pub fn into_value(self) -> Value {
        match self {
            Self::Mapping(entries) => Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, value.into_value()))
                    .collect(),
            ),
            Self::List(items) => Value::Array(items.into_iter().map(Self::into_value).collect()),
            Self::Scalar(value) => value,
        }
    }

    /// Takes a key out of a mapping, with its value; [`None`] where the
    /// mapping does not hold it.
    pub(crate) fn take(entries: &mut Vec<(String, Self)>, key: &str) -> Option<Self> {
        let index = entries.iter().position(|(name, _)| name == key)?;
        Some(entries.remove(index).1)
    }
}

/// Adds a key to a mapping as JavaScript does: in place of the same key
/// written before, else last.
fn put(entries: &mut Vec<(String, Written)>, key: String, value: Written) {
    match entries.iter_mut().find(|(name, _)| *name == key) {
        Some(slot) => slot.1 = value,
        None => entries.push((key, value)),
    }
}

impl<'de> Deserialize<'de> for Written {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(WrittenVisitor)
    }
}

/// Reads a [`Written`] value in the order the parser hands its parts over,
/// which is the order of the file.
struct WrittenVisitor;

impl<'de> Visitor<'de> for WrittenVisitor {
    type Value = Written;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a value of JSON")
    }

    fn visit_unit<E>(self) -> Result<Written, E> {
        Ok(Written::Scalar(Value::Null))
    }

    fn visit_bool<E>(self, flag: bool) -> Result<Written, E> {
        Ok(Written::Scalar(Value::Bool(flag)))
    }

    fn visit_i64<E>(self, number: i64) -> Result<Written, E> {
        Ok(Written::Scalar(Value::from(number)))
    }

    fn visit_u64<E>(self, number: u64) -> Result<Written, E> {
        Ok(Written::Scalar(Value::from(number)))
    }

    fn visit_f64<E>(self, number: f64) -> Result<Written, E> {
        Ok(Written::Scalar(Value::from(number)))
    }

    fn visit_str<E>(self, text: &str) -> Result<Written, E> {
        Ok(Written::Scalar(Value::from(text)))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Written, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Written::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Written, A::Error> {
        let mut entries = Vec::new();
        while let Some((key, value)) = map.next_entry::<String, Written>()? {
            put(&mut entries, key, value);
        }
        Ok(Written::Mapping(entries))
    }
}

/// The value a file of a linter's configuration holds, its keys in the
/// order written: JSON with comments, or YAML, its values as
/// [`rules::json`] gives them. A file in JavaScript is never handed here. An
/// empty file of YAML holds null.
///
/// # Errors
///
/// Where the file does not read, with the parser's words.
pub(crate) fn parse(format: Format, source: &str) -> Result<Written, String> {
    match format {
        Format::Jsonc => nesting::read_jsonc_as(source, &jsonc_parser::ParseOptions::default())
            .map_err(|unread| unread.to_string()),
        Format::Yaml | Format::Script => {
            let documents = nesting::load_yaml(source).map_err(|error| error.to_string())?;
            Ok(documents
                .first()
                .map_or(Written::Scalar(Value::Null), written))
        }
    }
}

/// A YAML value as [`Written`], its mappings in their order. A key that is
/// not text is written out as YAML would show it, as [`rules::json`] does.
pub(crate) fn written(yaml: &Yaml) -> Written {
    match yaml {
        Yaml::Hash(hash) => {
            let mut entries = Vec::new();
            for (key, value) in hash {
                let key = match key {
                    Yaml::String(name) => name.clone(),
                    other => rules::json(other).to_string(),
                };
                put(&mut entries, key, written(value));
            }
            Written::Mapping(entries)
        }
        Yaml::Array(items) => Written::List(items.iter().map(written).collect()),
        other => Written::Scalar(rules::json(other)),
    }
}

/// The form a linter's matcher reads in `glob` and the matcher the tool
/// builds with would read as something else, in words; [`None`] where it
/// holds none. Prettier (micromatch) and Stylelint both read a pattern with
/// picomatch, which can read these forms differently from the tool:
///
/// - a group, `(...)`, with or without `*`, `?`, `+`, `@` or `!` before it,
///   is either of its parts there and its own text here, and a `|` parts
///   alternatives there, also outside a group, and is its own text here;
/// - a class such as `[[:digit:]]` is a digit there and a set of characters
///   here; a class that starts with `!` holds the `!` there and takes the
///   rest out here; a class that holds none of `-*+?.^${}()|[]`, such as
///   `[ab]`, also matches its own text there; a class that does not start
///   with `^` and holds a `/`, or a range whose ends enclose one, such as
///   `[/-]` or `[.-0]`, can match a `/` there and never matches one here;
/// - a sequence, `{1..3}`, is expanded there and one alternative here; a
///   pair of braces without a `,` at its own level, such as `{x}`, is its own
///   text there and an alternative here; an empty alternative, as in `{,x}`,
///   matches the empty text there and is dropped here;
/// - a `+` right after a class or a pair of braces repeats it there, once or
///   more, and is its own text here, and `++` is read as `\++` there, or
///   matches nothing as `+++`;
/// - a run of three `*` or more is a `*` that may end in a `/` there, and
///   Prettier's `&./***` even matches `a/b`;
/// - a `**` beside a brace or a `,`, as in `**{a,b}` or `{**,a}`, crosses a
///   `/` there, also where it is not a whole segment, and stops at one here;
/// - a pattern that ends in `**/` matches no file there and every file here;
/// - an empty segment beside a `**`, `//**` or `**//`, is taken together
///   with that `**` there, to Stylelint in the pattern it matches a file's
///   name with;
/// - an alternative that is a lone `*`, as in `{a,*}`, matches the empty
///   text there, so that `web/**/{a,*}` also matches `web`, which
///   `web/**/*` does not;
/// - a `!` after a leading `!` or `./` takes the `!` before it back to
///   Prettier and is a negation to Stylelint, which hands the pattern as
///   written to its matcher of names, and is its own text here;
/// - a double quote makes what it encloses plain text there and is its own
///   text here;
/// - a backslash is a `/` to Stylelint, which turns every `\` into one, and
///   starts an escape here, as it does for micromatch, where a `\` before a
///   letter reaches the regular expression as such (`\b`, `\d`).
///
/// `glob` is the pattern as written, with its leading `!` and `./`. A pattern
/// that holds one of these forms fails by name, so the check never reads a
/// pattern differently from the linter in an editor. A class that takes
/// characters out, `[^...]`, never matches a `/` there; the tool builds it so
/// ([`separated`]).
pub(crate) fn unread_form(glob: &str) -> Option<&'static str> {
    if second_negation(glob) {
        Some("a `!` after a leading `!` or `./`, such as `!!a` or `./!a`")
    } else if glob.contains('(') {
        Some("a group, `(...)`")
    } else if glob.contains('|') {
        Some("a bar, `|`")
    } else if glob.contains('"') {
        Some("a double quote, `\"`")
    } else if glob.contains('\\') {
        Some("a backslash, `\\`")
    } else if glob.contains("[[:") {
        Some("a class of characters, `[[:...:]]`")
    } else if let Some(form) = classes(glob).into_iter().find_map(unread_class) {
        Some(form)
    } else if glob.contains("]+") || glob.contains("}+") {
        Some("a repetition, `]+` or `}+`")
    } else if glob.contains("++") {
        Some("a doubled plus, `++`")
    } else if glob.contains("***") {
        Some("a run of three `*` or more, `***`")
    } else if glob.match_indices("**").any(|(at, _)| {
        glob[..at].ends_with(['{', ',']) || glob[at + 2..].starts_with(['{', ',', '}'])
    }) {
        Some("a `**` beside a brace or a `,`, such as `**{` or `{**,a}`")
    } else if glob.ends_with("**/") {
        Some("a pattern that ends in `**/`")
    } else if glob.contains("//**") || glob.contains("**//") {
        Some("an empty segment beside a `**`, `//**` or `**//`")
    } else if ["{*,", ",*,", ",*}"].iter().any(|lone| glob.contains(lone)) {
        Some("an alternative that is a lone `*`, such as `{a,*}`")
    } else if glob
        .split('{')
        .skip(1)
        .any(|after| after.split('}').next().unwrap_or(after).contains(".."))
    {
        Some("a sequence, `{a..b}`")
    } else {
        unread_braces(glob)
    }
}

/// Whether a `!` follows a leading `!` or `./` (see [`unread_form`]).
fn second_negation(glob: &str) -> bool {
    let mut rest = glob;
    let mut led = false;
    loop {
        if let Some(after) = rest.strip_prefix("./") {
            rest = after;
            led = true;
        } else if let Some(after) = rest.strip_prefix('!') {
            if led {
                return true;
            }
            rest = after;
            led = true;
        } else {
            return false;
        }
    }
}

/// Where each class in `glob` lies: the byte range of what it holds, between
/// its `[` and its `]`. A `]` right after the `[`, or after a `!` or `^` that
/// starts the class, belongs to it, as both matchers read it; a `[` that is
/// never closed opens no class.
fn class_ranges(glob: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(open) = glob[from..].find('[') {
        let start = from + open + 1;
        let inside = &glob[start..];
        let lead = usize::from(inside.starts_with(['!', '^']));
        let first = lead + usize::from(inside[lead..].starts_with(']'));
        let Some(close) = inside[first..].find(']') else {
            break;
        };
        let end = start + first + close;
        found.push(start..end);
        from = end + 1;
    }
    found
}

/// What a class holds, between its `[` and its `]`, for each class in
/// `glob` (see [`class_ranges`]).
fn classes(glob: &str) -> Vec<&str> {
    class_ranges(glob)
        .into_iter()
        .map(|range| &glob[range])
        .collect()
}

/// `glob` with a `/` added to every class that takes characters out,
/// `[^...]`, as picomatch adds one, so that such a class never matches a `/`
/// in the tool either: `web[^_]x.css` does not match `web/x.css`. The `/` is
/// put last, before a `-` that ends the class, so that it starts no range.
#[must_use]
pub(crate) fn separated(glob: &str) -> String {
    let mut built = String::with_capacity(glob.len());
    let mut copied = 0;
    for range in class_ranges(glob) {
        if !glob[range.clone()].starts_with('^') {
            continue;
        }
        let inside = &glob[range.clone()];
        let at = if inside.len() > 2 && inside.ends_with('-') {
            range.end - 1
        } else {
            range.end
        };
        built.push_str(&glob[copied..at]);
        built.push('/');
        copied = at;
    }
    built.push_str(&glob[copied..]);
    built
}

/// The form a class is read as differently, from what it holds; see
/// [`unread_form`].
fn unread_class(inside: &str) -> Option<&'static str> {
    if inside.starts_with('!') {
        Some("a class that starts with `!`, `[!...]`")
    } else if !inside.contains(|c| "-*+?.^${}()|[]".contains(c)) {
        Some("a class of plain characters, such as `[ab]`")
    } else if !inside.starts_with('^') && class_can_match_slash(inside) {
        Some("a class that can match a `/`, such as `[/-]` or `[.-0]`")
    } else {
        None
    }
}

/// Whether a class that does not take characters out, from what it holds,
/// holds a `/` or a range `x-y` whose ends enclose one, so that picomatch lets
/// it match a `/` where the tool's matcher never does; see [`unread_form`].
fn class_can_match_slash(inside: &str) -> bool {
    let chars: Vec<char> = inside.chars().collect();
    let mut at = 0;
    while let Some(&first) = chars.get(at) {
        if let (Some('-'), Some(&last)) = (chars.get(at + 1), chars.get(at + 2)) {
            if first <= '/' && '/' <= last {
                return true;
            }
            at += 3;
        } else if first == '/' {
            return true;
        } else {
            at += 1;
        }
    }
    false
}

/// The form a pair of braces in `glob` is read as differently, at any depth:
/// one without a `,` at its own level, or one with an empty alternative; see
/// [`unread_form`]. Braces that do not pair fail when the pattern is built.
fn unread_braces(glob: &str) -> Option<&'static str> {
    /// A pair of braces that is open: whether it has a `,` at its own level,
    /// and whether its current alternative holds anything yet.
    struct Open {
        comma: bool,
        filled: bool,
    }
    let empty = Some("an empty alternative, as in `{,a}`");
    let mut open: Vec<Open> = Vec::new();
    for c in glob.chars() {
        match (c, open.last_mut()) {
            ('{', _) => open.push(Open {
                comma: false,
                filled: false,
            }),
            (',', Some(top)) => {
                if !top.filled {
                    return empty;
                }
                top.comma = true;
                top.filled = false;
            }
            ('}', Some(top)) => {
                if !top.comma {
                    return Some("a pair of braces without a `,`, such as `{a}`");
                }
                if !top.filled {
                    return empty;
                }
                open.pop();
                if let Some(outer) = open.last_mut() {
                    outer.filled = true;
                }
            }
            (_, Some(top)) => top.filled = true,
            (_, None) => {}
        }
    }
    None
}

/// A pattern without the `./` it starts with, however often it is written.
pub(crate) fn from_root(mut pattern: &str) -> &str {
    while let Some(rest) = pattern.strip_prefix("./") {
        pattern = rest;
    }
    pattern
}

/// Something in a linter's configuration that is not handed over, which
/// fails the check that runs the linter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The file it is in.
    pub file: RelativePath,
    /// What is wrong, naming the key.
    pub message: String,
}

/// A file of a linter's configuration that the tool does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    /// The file, from the repository root.
    pub file: RelativePath,
    /// Why it is not read, a sentence that starts with "not read".
    pub why: String,
}

/// Where a linter's configuration stands in the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located<'a> {
    /// The one file the tool reads, if the repository has one.
    pub file: Option<&'a RelativePath>,
    /// Every other file of the linter's configuration, which the tool does
    /// not read, in the order of `files`.
    pub unread: Vec<Unread>,
}

/// Finds the configuration of `program`, called `name`, among `files`, the
/// files of the repository from its root: the first of its names under
/// `configuration` that stands at the root, and every other file of its
/// configuration, which is not read. `kept` says whether a file is one the
/// repository keeps in its checks: one an `[[exclude]]` entry takes out is
/// never named as not read.
#[must_use]
pub fn locate<'a>(
    files: &[&'a RelativePath],
    kept: &dyn Fn(&RelativePath) -> bool,
    name: &ProgramName,
    program: &Program,
) -> Located<'a> {
    let at_root = |wanted: &str| {
        files
            .iter()
            .copied()
            .find(|file| file.to_string() == wanted)
    };
    let file = program
        .configuration
        .iter()
        .find_map(|wanted| at_root(wanted));
    let names = program
        .configuration
        .iter()
        .map(|wanted| format!("`{wanted}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let unread = files
        .iter()
        .filter(|candidate| Some(**candidate) != file)
        .filter_map(|candidate| {
            let path = candidate.to_string();
            let listed = |list: &[String]| {
                list.iter()
                    .any(|wanted| path == *wanted || path.ends_with(&format!("/{wanted}")))
            };
            // A name the register lists as not read is code, which the tool
            // never runs, or a file of data the linter would read by itself
            // and the tool never reads, wherever it lies; its format says
            // which. A name the tool reads, in a folder below the root, is a
            // difference for that folder.
            let code = matches!(rules::format(candidate), Format::Script);
            let why = if code && listed(&program.configuration_not_read) {
                format!(
                    "not read: the tool reads the configuration of {name} only as data, from one \
                     file at the root of the repository ({names}), and never runs this one"
                )
            } else if !listed(&program.configuration) && !listed(&program.configuration_not_read) {
                return None;
            } else if program.configuration.contains(&path) {
                format!(
                    "not read: the tool reads the configuration of {name} from one file at the \
                     root of the repository, and that is `{}`",
                    file.map(ToString::to_string).unwrap_or_default()
                )
            } else if !listed(&program.configuration) {
                format!(
                    "not read: the tool reads the configuration of {name} from one file at the \
                     root of the repository ({names}) and never this one, which {name} would \
                     read by itself"
                )
            } else {
                format!(
                    "not read: the tool reads the configuration of {name} from one file at the \
                     root of the repository ({names}), and from no folder below it; a difference \
                     for a folder belongs in that file, as a pattern"
                )
            };
            if !kept(candidate) {
                return None;
            }
            Some(Unread {
                file: (*candidate).clone(),
                why,
            })
        })
        .collect();
    Located { file, unread }
}

/// Every file of a linter's configuration in the repository that the tool
/// does not read, for every program the register names files of its
/// configuration for, and beside them the other files Prettier and Stylelint
/// would read ([`prettier::beside`], [`stylelint::beside`]), read through
/// `read` where their content decides it: each one an error of phase 0
/// ([`Rule::UnreadConfiguration`]), since the linter would follow it wherever
/// it runs by hand, and the check never does. After them, each configuration
/// of a program that no check starts any more, a warning
/// ([`crate::unread::findings`]).
#[must_use]
pub fn findings(analysis: &Analysis, register: &Register, read: &Read<'_>) -> Vec<Finding> {
    let nodes = analysis.tree.files();
    let files: Vec<&RelativePath> = nodes.iter().map(|(node, _)| &node.path).collect();
    let excluded: BTreeSet<&RelativePath> = nodes
        .iter()
        .filter(|(_, coverage)| matches!(coverage, Coverage::Excluded { .. }))
        .map(|(node, _)| &node.path)
        .collect();
    let kept = |file: &RelativePath| !excluded.contains(file);
    let mut found: Vec<Finding> = register
        .program
        .iter()
        .flat_map(|(name, program)| {
            let mut unread = locate(&files, &kept, name, program).unread;
            unread.extend(match name.as_str() {
                prettier::NAME => prettier::beside(&files, &kept, read),
                stylelint::NAME => stylelint::beside(&files, &kept, read),
                _ => Vec::new(),
            });
            unread
        })
        .map(|unread| Finding::error(Rule::UnreadConfiguration, unread.why).at(unread.file))
        .collect();
    found.extend(crate::unread::findings(analysis));
    found
}
