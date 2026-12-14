//! clang-format's configuration, read as data from `.clang-format` at the
//! root of the repository, for the C and C++ check.
//!
//! clang-format would look for its configuration itself: in the folder of
//! each file and in every folder above it, under two names, and it would take
//! its base from the file of a folder above where a style says
//! `BasedOnStyle: InheritParentConfig`. The check hands it the file the tool
//! wrote instead, by its place (`--style=file:<path>`), and every file to
//! format on its standard input, and starts it in a folder of its own outside
//! the repository, so that clang-format finds no file of its own there, a
//! list of files it leaves out (`.clang-format-ignore`) included.
//!
//! The file is YAML and may hold several documents, one per language. The tool
//! carries over every key of each document that the pinned clang-format reads
//! ([`KEYS`]); clang-format itself holds what a key's value may be. Each other
//! key fails the check by name and is not handed over. So does
//! `BasedOnStyle: InheritParentConfig`, which takes the base from another
//! file, and every setting that leaves code as it is written, at any value
//! but the one that switches it off ([`UNFORMATTED`]): the only way to leave
//! code unformatted is the switch in the file with its allowance. Without the
//! file, clang-format's own default holds, the LLVM style.
//!
//! The other files of clang-format's configuration are named by
//! [`super::locate`], as for every linter under the rule: a `.clang-format`
//! in a folder below the root, and `_clang-format` and `.clang-format-ignore`
//! wherever they lie, which the register names as not read.

use yaml_rust2::{Yaml, YamlEmitter};

use super::{Problem, locate};
use crate::ignored::Read;
use crate::names::ProgramName;
use crate::nesting;
use crate::path::RelativePath;
use crate::programs::Program;
use crate::register::Register;

/// The program's name in the register.
pub const NAME: &str = "clang-format";

/// The keys the tool carries over: every key clang-format 23.1.5 reads from
/// a configuration, as its source names them (`clang/lib/Format/Format.cpp`
/// at `llvmorg-23.1.5`), `BasedOnStyle` and `Language` among them. An older
/// name clang-format still reads for one of them is not among them.
pub const KEYS: &[&str] = &[
    "AccessModifierOffset",
    "AlignAfterOpenBracket",
    "AlignArrayOfStructures",
    "AlignConsecutiveAssignments",
    "AlignConsecutiveBitFields",
    "AlignConsecutiveDeclarations",
    "AlignConsecutiveMacros",
    "AlignConsecutiveShortCaseStatements",
    "AlignConsecutiveTableGenBreakingDAGArgColons",
    "AlignConsecutiveTableGenCondOperatorColons",
    "AlignConsecutiveTableGenDefinitionColons",
    "AlignEscapedNewlines",
    "AlignOperands",
    "AlignTrailingComments",
    "AllowAllArgumentsOnNextLine",
    "AllowAllParametersOfDeclarationOnNextLine",
    "AllowBreakBeforeNoexceptSpecifier",
    "AllowBreakBeforeQtProperty",
    "AllowShortBlocksOnASingleLine",
    "AllowShortCaseExpressionOnASingleLine",
    "AllowShortCaseLabelsOnASingleLine",
    "AllowShortCompoundRequirementOnASingleLine",
    "AllowShortEnumsOnASingleLine",
    "AllowShortFunctionsOnASingleLine",
    "AllowShortIfStatementsOnASingleLine",
    "AllowShortLambdasOnASingleLine",
    "AllowShortLoopsOnASingleLine",
    "AllowShortNamespacesOnASingleLine",
    "AllowShortRecordOnASingleLine",
    "AlwaysBreakAfterDefinitionReturnType",
    "AlwaysBreakBeforeMultilineStrings",
    "AttributeMacros",
    "BasedOnStyle",
    "BinPackLongBracedList",
    "BitFieldColonSpacing",
    "BracedInitializerIndentWidth",
    "BraceWrapping",
    "BreakAdjacentStringLiterals",
    "BreakAfterAttributes",
    "BreakAfterJavaFieldAnnotations",
    "BreakAfterOpenBracketBracedList",
    "BreakAfterOpenBracketFunction",
    "BreakAfterOpenBracketIf",
    "BreakAfterOpenBracketLoop",
    "BreakAfterOpenBracketSwitch",
    "BreakAfterReturnType",
    "BreakArrays",
    "BreakBeforeBinaryOperators",
    "BreakBeforeBraces",
    "BreakBeforeCloseBracketBracedList",
    "BreakBeforeCloseBracketFunction",
    "BreakBeforeCloseBracketIf",
    "BreakBeforeCloseBracketLoop",
    "BreakBeforeCloseBracketSwitch",
    "BreakBeforeConceptDeclarations",
    "BreakBeforeInlineASMColon",
    "BreakBeforeReturnType",
    "BreakBeforeTemplateCloser",
    "BreakBeforeTernaryOperators",
    "BreakBinaryOperations",
    "BreakConstructorInitializers",
    "BreakFunctionDeclarationParameters",
    "BreakFunctionDefinitionParameters",
    "BreakInheritanceList",
    "BreakStringLiterals",
    "BreakTemplateDeclarations",
    "ColumnLimit",
    "CommentPragmas",
    "CompactNamespaces",
    "ConstructorInitializerIndentWidth",
    "ContinuationIndentWidth",
    "Cpp11BracedListStyle",
    "DerivePointerAlignment",
    "DisableFormat",
    "EmptyLineAfterAccessModifier",
    "EmptyLineBeforeAccessModifier",
    "EnumTrailingComma",
    "ExperimentalAutoDetectBinPacking",
    "FixNamespaceComments",
    "ForEachMacros",
    "IfMacros",
    "IncludeBlocks",
    "IncludeCategories",
    "IncludeIsMainRegex",
    "IncludeIsMainSourceRegex",
    "IndentAccessModifiers",
    "IndentCaseBlocks",
    "IndentCaseLabels",
    "IndentExportBlock",
    "IndentExternBlock",
    "IndentGotoLabels",
    "IndentPPDirectives",
    "IndentRequiresClause",
    "IndentWidth",
    "IndentWrappedFunctionNames",
    "InsertBraces",
    "InsertNewlineAtEOF",
    "InsertTrailingCommas",
    "IntegerLiteralSeparator",
    "JavaImportGroups",
    "JavaScriptQuotes",
    "JavaScriptWrapImports",
    "KeepEmptyLines",
    "KeepFormFeed",
    "LambdaBodyIndentation",
    "Language",
    "LineEnding",
    "MacroBlockBegin",
    "MacroBlockEnd",
    "Macros",
    "MacrosSkippedByRemoveParentheses",
    "MainIncludeChar",
    "MaxEmptyLinesToKeep",
    "NamespaceIndentation",
    "NamespaceMacros",
    "NumericLiteralCase",
    "ObjCBinPackProtocolList",
    "ObjCBlockIndentWidth",
    "ObjCBreakBeforeNestedBlockParam",
    "ObjCPropertyAttributeOrder",
    "ObjCSpaceAfterMethodDeclarationPrefix",
    "ObjCSpaceAfterProperty",
    "ObjCSpaceBeforeProtocolList",
    "OneLineFormatOffRegex",
    "PackArguments",
    "PackConstructorInitializers",
    "PackParameters",
    "PenaltyBreakAssignment",
    "PenaltyBreakBeforeFirstCallParameter",
    "PenaltyBreakBeforeMemberAccess",
    "PenaltyBreakComment",
    "PenaltyBreakFirstLessLess",
    "PenaltyBreakOpenParenthesis",
    "PenaltyBreakScopeResolution",
    "PenaltyBreakString",
    "PenaltyBreakTemplateDeclaration",
    "PenaltyExcessCharacter",
    "PenaltyIndentedWhitespace",
    "PenaltyReturnTypeOnItsOwnLine",
    "PointerAlignment",
    "PPIndentWidth",
    "QualifierAlignment",
    "QualifierOrder",
    "RawStringFormats",
    "ReferenceAlignment",
    "ReflowComments",
    "RemoveBracesLLVM",
    "RemoveEmptyLinesInUnwrappedLines",
    "RemoveParentheses",
    "RemoveSemicolon",
    "RequiresClausePosition",
    "RequiresExpressionIndentation",
    "SeparateDefinitionBlocks",
    "ShortNamespaceLines",
    "SkipMacroDefinitionBody",
    "SortIncludes",
    "SortJavaStaticImport",
    "SortUsingDeclarations",
    "SpaceAfterCStyleCast",
    "SpaceAfterLogicalNot",
    "SpaceAfterOperatorKeyword",
    "SpaceAfterTemplateKeyword",
    "SpaceAroundPointerQualifiers",
    "SpaceBeforeAssignmentOperators",
    "SpaceBeforeCaseColon",
    "SpaceBeforeCpp11BracedList",
    "SpaceBeforeCtorInitializerColon",
    "SpaceBeforeEnumUnderlyingTypeColon",
    "SpaceBeforeInheritanceColon",
    "SpaceBeforeJsonColon",
    "SpaceBeforeParens",
    "SpaceBeforeParensOptions",
    "SpaceBeforeRangeBasedForLoopColon",
    "SpaceBeforeSquareBrackets",
    "SpaceInEmptyBraces",
    "SpacesBeforeTrailingComments",
    "SpacesInAngles",
    "SpacesInContainerLiterals",
    "SpacesInLineCommentPrefix",
    "SpacesInParens",
    "SpacesInParensOptions",
    "SpacesInSquareBrackets",
    "Standard",
    "StatementAttributeLikeMacros",
    "StatementMacros",
    "TableGenBreakingDAGArgOperators",
    "TableGenBreakInsideDAGArg",
    "TabWidth",
    "TemplateNames",
    "TypenameMacros",
    "TypeNames",
    "UseTab",
    "VariableTemplates",
    "VerilogBreakBetweenInstancePorts",
    "WhitespaceSensitiveMacros",
    "WrapNamespaceBodyWithEmptyLines",
];

/// The value of a setting that switches it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Off {
    /// `false`.
    False,
    /// Empty text.
    EmptyText,
    /// An empty list.
    EmptyList,
    /// Any style but `none`, in any letter case.
    AStyle,
}

impl Off {
    /// Whether `value` is the value that switches the setting off.
    #[must_use]
    pub fn holds(self, value: &Yaml) -> bool {
        match self {
            Self::False => *value == Yaml::Boolean(false),
            Self::EmptyText => value.as_str() == Some(""),
            Self::EmptyList => value.as_vec().is_some_and(Vec::is_empty),
            Self::AStyle => value
                .as_str()
                .is_some_and(|style| !style.eq_ignore_ascii_case("none")),
        }
    }

    /// The value in words.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::False => "`false`",
            Self::EmptyText => "empty text",
            Self::EmptyList => "an empty list",
            Self::AStyle => "a style other than `none`",
        }
    }
}

/// The settings that leave code as it is written, each with what it leaves
/// so and the value that switches it off: the one rule of the check is that
/// only a stretch switched off in the file, with its allowance, stays as
/// written, so each of them is refused by name at any other value.
pub const UNFORMATTED: &[(&str, &str, Off)] = &[
    ("DisableFormat", "every file", Off::False),
    ("BasedOnStyle", "every file", Off::AStyle),
    (
        "OneLineFormatOffRegex",
        "the lines it matches",
        Off::EmptyText,
    ),
    (
        "SkipMacroDefinitionBody",
        "the body of every macro definition",
        Off::False,
    ),
    (
        "WhitespaceSensitiveMacros",
        "the arguments of every macro it names",
        Off::EmptyList,
    ),
];

/// What the C and C++ check hands clang-format: the configuration the tool
/// wrote, as YAML, or [`None`] where clang-format's own default holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Handed {
    /// The configuration, one YAML document per document of the file.
    pub style: Option<String>,
}

/// Reads clang-format's configuration with the names the register gives its
/// files, as [`read`] does; a register without clang-format names none, and
/// then nothing is read.
#[must_use]
pub fn read_in(
    register: &Register,
    files: &[&RelativePath],
    kept: &dyn Fn(&RelativePath) -> bool,
    source: &Read<'_>,
) -> (Handed, Vec<Problem>) {
    match register
        .program
        .iter()
        .find(|(name, _)| name.as_str() == NAME)
    {
        Some((name, program)) => read(files, kept, name, program, source),
        None => (Handed::default(), Vec::new()),
    }
}

/// Reads clang-format's configuration, the program `name` of the register,
/// among `files`, the files of the repository from its root, through
/// `source`: what the check hands over, and every problem, each naming its
/// file and key. A problem drops what it is about and nothing else, so the
/// check still formats with the rest, and every problem fails it. `kept` says
/// which files the repository keeps in its checks (see [`locate`]).
#[must_use]
pub fn read(
    files: &[&RelativePath],
    kept: &dyn Fn(&RelativePath) -> bool,
    name: &ProgramName,
    program: &Program,
    source: &Read<'_>,
) -> (Handed, Vec<Problem>) {
    let located = locate(files, kept, name, program);
    let mut problems: Vec<Problem> = located
        .unread
        .into_iter()
        .map(|unread| Problem {
            file: unread.file,
            message: unread.why,
        })
        .collect();
    let Some(file) = located.file else {
        return (Handed::default(), problems);
    };
    let written = source(file).and_then(|text| style(&text, &program.version));
    let handed = match written {
        Ok((style, refused)) => {
            problems.extend(refused.into_iter().map(|message| Problem {
                file: file.clone(),
                message,
            }));
            Handed { style }
        }
        Err(error) => {
            problems.push(Problem {
                file: file.clone(),
                message: format!(
                    "cannot be read, so nothing of it is handed to clang-format: {error}"
                ),
            });
            Handed::default()
        }
    };
    (handed, problems)
}

/// The configuration the tool hands clang-format from the text of
/// `.clang-format`, and why each key that is not handed over is not:
/// [`None`] for a file without a key, where clang-format's own default holds.
/// `version` is the version of the pinned clang-format, which the reasons
/// name.
///
/// # Errors
///
/// Where the text is no YAML, with the parser's words.
pub fn style(text: &str, version: &str) -> Result<(Option<String>, Vec<String>), String> {
    let documents = nesting::load_yaml(text).map_err(|error| error.to_string())?;
    let mut refused = Vec::new();
    let mut kept = Vec::new();
    for document in documents {
        let entries = match document {
            Yaml::Hash(entries) => entries,
            Yaml::Null => continue,
            _ => {
                refused.push(
                    "a document that is no mapping of keys is not handed to clang-format"
                        .to_owned(),
                );
                continue;
            }
        };
        let mut carried = yaml_rust2::yaml::Hash::new();
        for (key, value) in entries {
            match judged(&key, &value, version) {
                Ok(()) => {
                    carried.insert(key, value);
                }
                Err(why) => refused.push(why),
            }
        }
        if !carried.is_empty() {
            kept.push(Yaml::Hash(carried));
        }
    }
    if kept.is_empty() {
        return Ok((None, refused));
    }
    let mut written = String::new();
    for document in &kept {
        let mut part = String::new();
        // Writing into a String fails only for a value YAML cannot hold, and
        // every value here came out of a YAML file.
        let _ = YamlEmitter::new(&mut part).dump(document);
        written.push_str(&part);
        written.push('\n');
    }
    Ok((Some(written), refused))
}

/// Whether a key and its value are handed over, or why not.
fn judged(key: &Yaml, value: &Yaml, version: &str) -> Result<(), String> {
    let Some(name) = key.as_str().filter(|name| KEYS.contains(name)) else {
        let shown = key
            .as_str()
            .map_or_else(|| crate::rules::json(key).to_string(), ToOwned::to_owned);
        return Err(format!(
            "`{shown}` is not an option clang-format {version} names, so it is not handed to \
             clang-format"
        ));
    };
    if name == "BasedOnStyle"
        && value
            .as_str()
            .is_some_and(|style| style.eq_ignore_ascii_case("InheritParentConfig"))
    {
        return Err(
            "`BasedOnStyle: InheritParentConfig` is not handed to clang-format: it takes the base \
             of the style from a file in a folder above, and the tool reads one file"
                .to_owned(),
        );
    }
    match UNFORMATTED
        .iter()
        .find(|(setting, _, off)| *setting == name && !off.holds(value))
    {
        Some((setting, left, off)) => Err(format!(
            "`{setting}` is not handed to clang-format: at any value but {}, it leaves {left} as \
             it is written, and only a stretch switched off in the file, with its allowance and \
             its reason, stays as written",
            off.words()
        )),
        None => Ok(()),
    }
}
