//! Patterns, defaults, and how the two are resolved against each other.

// A test that cannot read its own defaults has nothing to say.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nebensound_repo::central::CentralError;
use nebensound_repo::names::{Extension, Reason};
use nebensound_repo::path::RelativePath;
use nebensound_repo::pattern::{Pattern, PatternError};
use nebensound_repo::{Central, Declaration, Ruling, Tree};

fn path(value: &str) -> RelativePath {
    RelativePath::new(value).expect("a path")
}

/// The smallest Dependabot policy the defaults can hold.
const DEPENDABOT: &str = "\n[dependabot]\ninterval = \"weekly\"\nopen-pull-requests-limit = 5\n\
                          commit-prefix = \"deps\"\n\
                          [dependabot.group]\nname = \"all\"\nupdate-types = [\"minor\", \"patch\"]\n";

/// The smallest policy for Rust dependencies the defaults can hold.
const RUST_DEPENDENCIES: &str = "\n[rust-dependencies]\nregistries = []\nlicenses = []\n\
                                 internal-licenses = []\n\
                                 vulnerability = \"error\"\nyanked = \"error\"\n\
                                 unmaintained = \"warning\"\nunsound = \"warning\"\n";

/// Both policies the defaults hold.
const POLICY: &str = concat!(
    "\n[dependabot]\ninterval = \"weekly\"\nopen-pull-requests-limit = 5\n",
    "commit-prefix = \"deps\"\n",
    "[dependabot.group]\nname = \"all\"\nupdate-types = [\"minor\", \"patch\"]\n",
    "\n[rust-dependencies]\nregistries = []\nlicenses = []\ninternal-licenses = []\n",
    "vulnerability = \"error\"\nyanked = \"error\"\n",
    "unmaintained = \"warning\"\nunsound = \"warning\"\n",
    "\n[guidelines]\naddresses = []\n",
);

/// The smallest table of the coding guidelines the defaults can hold.
const GUIDELINES: &str = "\n[guidelines]\naddresses = []\n";

const REGISTER: &str = "[version]\n[check.rust]\nextensions = [\".rs\"]\n[build]\n[target]\n[preset]\n\
                        [ecosystem.cargo]\npackage-ecosystem = \"cargo\"\n\
                        manifests = [\"Cargo.toml\"]\n";

#[test]
fn a_pattern_is_a_type_a_name_or_a_path() {
    assert_eq!(
        Pattern::new("*.png").expect("a type"),
        Pattern::Type(Extension::new(".png").expect("an extension"))
    );
    assert_eq!(
        Pattern::new("**/LICENSE").expect("a name"),
        Pattern::Name("LICENSE".to_owned())
    );
    assert_eq!(
        Pattern::new("**/LICENSE-*").expect("the start of a name"),
        Pattern::Start("LICENSE-".to_owned())
    );
    assert_eq!(
        Pattern::new("crates/foo").expect("a path"),
        Pattern::Path(path("crates/foo"))
    );

    assert!(matches!(
        Pattern::new("*.pn/g"),
        Err(PatternError::Type { .. })
    ));
    assert!(matches!(
        Pattern::new("**/a/b"),
        Err(PatternError::Name { .. })
    ));
    for nothing in ["**/", "**/*", "**/a/b*"] {
        assert!(
            matches!(Pattern::new(nothing), Err(PatternError::Name { .. })),
            "{nothing} names no file"
        );
    }
    assert!(matches!(Pattern::new(""), Err(PatternError::Path { .. })));

    for message in [
        Pattern::new("*.pn/g").unwrap_err().to_string(),
        Pattern::new("**/a/b").unwrap_err().to_string(),
        Pattern::new("").unwrap_err().to_string(),
    ] {
        assert!(!message.is_empty(), "every refusal explains itself");
    }
}

#[test]
fn a_pattern_matches_and_writes_itself_back() {
    let png = Pattern::new("*.png").expect("a type");
    let license = Pattern::new("**/LICENSE").expect("a name");
    let vendor = Pattern::new("vendor").expect("a path");

    assert!(png.matches(&path("design/logo.png")));
    assert!(!png.matches(&path("design/logo.svg")));
    assert!(license.matches(&path("crates/a/LICENSE")));
    assert!(!license.matches(&path("LICENSE.md")));

    // A name matches every segment, not only the last one: otherwise the form
    // would be useless for the case it is written for.
    let modules = Pattern::new("**/node_modules").expect("a name");
    assert!(modules.matches(&path("assets/node_modules/ms/index.js")));
    assert!(modules.matches(&path("node_modules/x.js")));
    assert!(!modules.matches(&path("assets/node_modules_alt/x.js")));

    // The start of a name matches the file name alone, which has to go on and
    // to have no extension; the end of a version is none.
    let licenses = Pattern::new("**/LICENSE-*").expect("the start of a name");
    assert!(licenses.matches(&path("LICENSE-MIT")));
    assert!(licenses.matches(&path("crates/a/LICENSE-APACHE")));
    for version in ["LICENSE-APACHE-2.0", "LICENSE-GPL-3.0-only"] {
        assert!(licenses.matches(&path(version)), "{version}");
    }
    for other in [
        "LICENSE",
        "LICENSE-",
        "LICENSE-MIT.md",
        "OLD-LICENSE-MIT",
        "LICENSE-texts/run",
    ] {
        assert!(!licenses.matches(&path(other)), "{other}");
    }

    // A folder needs no pattern for that: a path contains by segment.
    assert!(vendor.matches(&path("vendor/thing.rs")));
    assert!(!vendor.matches(&path("vendored/thing.rs")));

    assert_eq!(png.to_string(), "*.png");
    assert_eq!(license.to_string(), "**/LICENSE");
    assert_eq!(licenses.to_string(), "**/LICENSE-*");
    assert_eq!(vendor.to_string(), "vendor");

    assert!(png.is_wildcard());
    assert!(license.is_wildcard());
    assert!(licenses.is_wildcard());
    assert!(!vendor.is_wildcard(), "a path is not a pattern");

    // A concrete path beats every pattern, a file name beats the start of one,
    // and that beats a type.
    assert!(vendor.specificity() > license.specificity());
    assert!(license.specificity() > licenses.specificity());
    assert!(licenses.specificity() > png.specificity());
    assert!(
        path("a/b/c").segments().len() > path("a").segments().len(),
        "and a longer path a shorter one"
    );
}

#[test]
fn the_more_specific_entry_wins_and_on_a_tie_the_inclusion() {
    let central = Central::parse(
        REGISTER,
        &format!(
            "[repo]\npipeline = {{ check = [] }}\n\n[[exclude]]\npath = \"*.png\"\nreason = \"image\"\n{POLICY}"
        ),
    )
    .expect("the defaults");

    // Excused centrally, nothing said locally.
    let quiet = Declaration::parse("[repo]\n").expect("a declaration");
    assert!(matches!(
        central.ruling(&quiet, &path("design/logo.png"), &Tree::default()),
        Ruling::Excluded { .. }
    ));

    // Equal specificity: the inclusion wins.
    let taken_back =
        Declaration::parse("[[include]]\npath = \"*.png\"\n\n[repo]\n").expect("a declaration");
    assert_eq!(
        central.ruling(&taken_back, &path("design/logo.png"), &Tree::default()),
        Ruling::Checked
    );

    // The concrete path beats the pattern — in the other direction as well.
    let deeper = Declaration::parse(
        "[[include]]\npath = \"*.png\"\n\n[repo]\n\n[[exclude]]\npath = \"design\"\nreason = \"design material\"\n",
    )
    .expect("a declaration");
    assert!(matches!(
        central.ruling(&deeper, &path("design/logo.png"), &Tree::default()),
        Ruling::Excluded { pattern, reason }
            if pattern.to_string() == "design" && reason.as_str() == "design material"
    ));

    // And what nobody names is checked.
    assert_eq!(
        central.ruling(&quiet, &path("src/lib.rs"), &Tree::default()),
        Ruling::Checked
    );
}

#[test]
fn a_repository_may_add_a_pattern_but_not_excuse_one() {
    let refused =
        Declaration::parse("[repo]\n\n[[exclude]]\npath = \"*.rs\"\nreason = \"too much work\"\n")
            .expect_err("a pattern in an exclusion is forbidden");
    let message = refused.to_string();
    assert!(message.contains("only add"), "{message}");

    assert!(
        Declaration::parse("[[include]]\npath = \"*.rs\"\n\n[repo]\n").is_ok(),
        "the other way round it is allowed"
    );
    assert!(
        Declaration::parse_central(
            "[repo]\npipeline = { check = [] }\n\n[[exclude]]\n\
                                    path = \"*.rs\"\nreason = \"allowed centrally\"\n"
        )
        .is_ok(),
        "centrally, work may be excused"
    );
}

#[test]
fn only_the_central_list_may_excuse_a_file_while_it_is_empty() {
    let refused = Declaration::parse(
        "[repo]\n\n[[exclude]]\npath = \"keep/.gitkeep\"\nreason = \"a marker\"\n\
         only-if-empty = true\n",
    )
    .expect_err("a repository may not set only-if-empty");
    let message = refused.to_string();
    assert!(
        message.contains("keep/.gitkeep sets only-if-empty"),
        "{message}"
    );

    let central = Declaration::parse_central(
        "[repo]\npipeline = { check = [] }\n\n[[exclude]]\npath = \"**/.gitkeep\"\n\
         reason = \"a marker\"\nonly-if-empty = true\n",
    )
    .expect("centrally, an exclusion may depend on the file being empty");
    assert!(central.exclude[0].only_if_empty);
}

#[test]
fn the_defaults_have_to_write_their_base_set_out() {
    // Each with a policy, so that the base set is what stops them.
    let with_policy = |defaults: &str| format!("{defaults}{POLICY}");
    for defaults in ["[repo]\npipeline = \"none\"\n", "[repo]\n"] {
        assert!(matches!(
            Central::parse(REGISTER, &with_policy(defaults)),
            Err(CentralError::BaseSetNotWrittenOut)
        ));
    }
    assert!(
        matches!(
            Central::parse(
                REGISTER,
                &with_policy("[repo]\npipeline = { check = [\"rustc\"] }\n")
            ),
            Err(CentralError::UnknownBaseCheck { check }) if check == "rustc"
        ),
        "a check the register does not know"
    );
    assert!(
        matches!(
            Central::parse(
                REGISTER,
                &with_policy("[repo]\npipeline = { check = [], dependabot = [\"crago\"] }\n")
            ),
            Err(CentralError::UnknownBaseCheck { check }) if check == "crago"
        ),
        "an ecosystem the register does not know"
    );
    assert!(Central::parse("not toml", "[repo]\n").is_err());
    assert!(Central::parse(REGISTER, "not toml").is_err());

    for message in [
        Central::parse(REGISTER, &with_policy("[repo]\n"))
            .unwrap_err()
            .to_string(),
        Central::parse("not toml", "[repo]\n")
            .unwrap_err()
            .to_string(),
        Central::parse(REGISTER, "not toml")
            .unwrap_err()
            .to_string(),
    ] {
        assert!(!message.is_empty());
    }
}

#[test]
fn the_defaults_hold_the_policy_for_rust_dependencies() {
    let base = "[repo]\npipeline = { check = [] }\n";
    let missing = Central::parse(REGISTER, &format!("{base}{DEPENDABOT}")).unwrap_err();
    assert!(matches!(missing, CentralError::RustDependencies { .. }));
    assert_eq!(
        missing.to_string(),
        "the policy for Rust dependencies in the defaults is missing: the defaults hold it under \
         [rust-dependencies]"
    );
    let unreadable = Central::parse(
        REGISTER,
        &format!(
            "{base}{DEPENDABOT}{}",
            RUST_DEPENDENCIES.replace("\"warning\"\nunsound", "\"silent\"\nunsound")
        ),
    )
    .unwrap_err();
    assert!(
        unreadable
            .to_string()
            .starts_with("the policy for Rust dependencies in the defaults is not readable: "),
        "{unreadable}"
    );
    let central = Central::parse(
        REGISTER,
        &format!("{base}{DEPENDABOT}{RUST_DEPENDENCIES}{GUIDELINES}"),
    )
    .expect("both policies");
    assert!(central.rust_dependencies().licenses.is_empty());
}

#[test]
fn every_licence_the_defaults_allow_carries_a_reason() {
    let base = format!("[repo]\npipeline = {{ check = [] }}\n{DEPENDABOT}");
    let policy = RUST_DEPENDENCIES.replace("licenses = []\ninternal-licenses = []\n", "");
    // An entry of the layer `layer`, the other layer empty.
    let with = |layer: &str, entry: &str| {
        let other = if layer == "licenses" {
            "internal-licenses"
        } else {
            "licenses"
        };
        Central::parse(
            REGISTER,
            &format!(
                "{base}{GUIDELINES}{policy}{other} = []\n\n[[rust-dependencies.{layer}]]\n{entry}"
            ),
        )
    };

    let central = with(
        "licenses",
        "name = \"MIT\"\nreason = \"tokio stands under it alone\"\n",
    )
    .expect("a licence of the base with its reason");
    let licenses = &central.rust_dependencies().licenses;
    assert_eq!(licenses.len(), 1);
    assert_eq!(licenses[0].name, "MIT");
    assert_eq!(licenses[0].reason.as_str(), "tokio stands under it alone");
    assert!(central.rust_dependencies().internal_licenses.is_empty());

    let central = with(
        "internal-licenses",
        "name = \"MPL-2.0\"\nreason = \"option-ext stands under it alone\"\n",
    )
    .expect("a licence of the addition for internal with its reason");
    let internal = &central.rust_dependencies().internal_licenses;
    assert_eq!(internal.len(), 1);
    assert_eq!(internal[0].name, "MPL-2.0");
    assert_eq!(
        internal[0].reason.as_str(),
        "option-ext stands under it alone"
    );
    assert!(central.rust_dependencies().licenses.is_empty());

    for layer in ["licenses", "internal-licenses"] {
        for (entry, problem) in [
            ("name = \"MIT\"\n", "missing field `reason`"),
            (
                "name = \"MIT\"\nreason = \"  \"\n",
                "a reason must say something, and this one is blank",
            ),
            (
                "name = \"MIT\"\nreason = \"r\"\nwhy = \"r\"\n",
                "unknown field `why`",
            ),
        ] {
            let error = with(layer, entry).unwrap_err();
            assert!(
                matches!(error, CentralError::RustDependencies { .. }),
                "{error}"
            );
            let message = error.to_string();
            assert!(
                message.starts_with(
                    "the policy for Rust dependencies in the defaults is not readable: "
                ),
                "{message}"
            );
            assert!(message.contains(problem), "{layer}: {message}");
        }
    }
    // A policy without the addition for internal does not read either.
    let error = Central::parse(
        REGISTER,
        &format!("{base}{GUIDELINES}{policy}licenses = []\n"),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("missing field `internal-licenses`"),
        "{error}"
    );
}

#[test]
fn the_defaults_hold_the_addresses_of_the_coding_guidelines() {
    let base = format!("[repo]\npipeline = {{ check = [] }}\n{DEPENDABOT}{RUST_DEPENDENCIES}");
    let missing = Central::parse(REGISTER, &base).unwrap_err();
    assert!(matches!(missing, CentralError::Guidelines { .. }));
    assert_eq!(
        missing.to_string(),
        "the addresses of the coding guidelines in the defaults are missing: the defaults hold \
         them under [guidelines]"
    );
    let unreadable = Central::parse(
        REGISTER,
        &format!("{base}\n[guidelines]\naddresses = []\nsite = \"x\"\n"),
    )
    .unwrap_err();
    assert!(
        unreadable.to_string().starts_with(
            "the addresses of the coding guidelines in the defaults are not readable: "
        ),
        "{unreadable}"
    );
    let central = Central::parse(REGISTER, &format!("{base}{GUIDELINES}")).expect("the table");
    assert!(central.guidelines().addresses.is_empty());
    assert_eq!(
        Central::builtin()
            .expect("what is compiled in")
            .guidelines()
            .addresses,
        ["https://github.com/Nebensound/coding-guidelines"]
    );
}

#[test]
fn what_is_compiled_in_carries_itself() {
    let central = Central::builtin().expect("what is compiled in");
    assert_eq!(central.base_checks().len(), 5);
    assert_eq!(
        central.base_dependabot().len(),
        1,
        "github-actions everywhere"
    );
    assert!(!central.defaults().exclude.is_empty());
    assert!(
        central
            .register()
            .check
            .contains_key(&nebensound_repo::names::CheckName::new("rust").expect("a name"))
    );

    // The defaults are themselves a declaration and carry reasons.
    for entry in &central.defaults().exclude {
        assert!(!entry.reason.as_str().is_empty());
    }
    let _ = Reason::new("x").expect("a reason");
}

const IMAGE: &str = "image, binary; no tool has an opinion about it";
const FONT: &str = "font, binary; no tool has an opinion about it";
const ARCHIVE: &str = "archive; its content is reachable by no check";
const FIRMWARE: &str = "firmware image; a generated result, not the source";
const CAD: &str = "CAD geometry; partly readable as text, but without a tool in the organization";
const LEGAL: &str = "legal text, taken over unchanged";
const UNFORMATTED: &str = "tool configuration without a formatter";
const LOCKFILE: &str = "lockfile in a format of its own; no tool in the organization checks it";
const COMMANDS: &str = "command list in a syntax of its own; no tool in the organization checks it";

/// What nobody checks, entry for entry: the pattern and its reason. A line
/// here takes a whole type out of every repository's check, so a typo in one
/// of them excuses the wrong files everywhere at once. The defaults have to
/// agree with this table in both directions.
const UNCHECKED_TABLE: &[(&str, &str)] = &[
    ("*.png", IMAGE),
    ("*.jpg", IMAGE),
    ("*.jpeg", IMAGE),
    ("*.gif", IMAGE),
    ("*.webp", IMAGE),
    (
        "*.svg",
        "image as source text; checkable, but without a formatter in the organization",
    ),
    ("*.ico", IMAGE),
    ("*.pdf", "rendered result, not the source"),
    (
        "*.xlsx",
        "spreadsheet document; packed XML that no tool here opens",
    ),
    (
        "*.docx",
        "text document; packed XML that no tool here opens",
    ),
    ("*.odt", "text document; packed XML that no tool here opens"),
    ("*.woff", FONT),
    ("*.woff2", FONT),
    ("*.ttf", FONT),
    ("*.otf", FONT),
    ("*.ttc", FONT),
    ("*.otc", FONT),
    ("*.zip", ARCHIVE),
    ("*.gz", ARCHIVE),
    ("*.tar", ARCHIVE),
    (
        "*.bin",
        "binary artifact; not a source, and no tool reads it",
    ),
    ("*.hex", FIRMWARE),
    ("*.elf", FIRMWARE),
    ("*.stl", CAD),
    ("*.step", CAD),
    (
        "*.gcode",
        "machine code; generated by the slicer, not written",
    ),
    ("*.db", "database file, binary; no tool reads it"),
    (
        "*.adocproject",
        "project file of the editor adoc Studio; written by the editor on every save",
    ),
    ("**/LICENSE", LEGAL),
    ("**/LICENSE-*", LEGAL),
    ("**/NOTICE", LEGAL),
    (
        "**/CODEOWNERS",
        "a syntax of its own, read by GitHub; no formatter for it",
    ),
    ("**/.gitignore", UNFORMATTED),
    ("**/.gitattributes", UNFORMATTED),
    ("**/.dockerignore", UNFORMATTED),
    ("**/.editorconfig", UNFORMATTED),
    ("**/yarn.lock", LOCKFILE),
    ("**/Gemfile.lock", LOCKFILE),
    ("**/justfile", COMMANDS),
    ("**/Makefile", COMMANDS),
    (
        "**/CMakeLists.txt",
        "build description in CMake's language; the C and C++ check builds the tests with it, \
         and no tool in the organization formats it",
    ),
    ("**/.gitkeep", MARKER),
    ("**/.keep", MARKER),
    (
        "**/py.typed",
        "an empty marker of a typed package (PEP 561)",
    ),
    (
        "**/.python-version",
        "a version number read by uv; no tool has an opinion about its format",
    ),
];

const MARKER: &str = "an empty marker that keeps a folder";

/// The entries of the table that hold only while the file is empty.
const ONLY_IF_EMPTY: &[&str] = &["**/.gitkeep", "**/.keep", "**/py.typed"];

#[test]
fn what_nobody_checks_is_exactly_the_unchecked_table() {
    let central = Central::builtin().expect("what is compiled in");

    // Compared as sets that still count: the order of the lines says nothing,
    // a second line for the same pattern would.
    let mut excused = central
        .defaults()
        .exclude
        .iter()
        .map(|entry| (entry.path.to_string(), entry.reason.as_str().to_owned()))
        .collect::<Vec<_>>();
    excused.sort();
    let mut pinned = UNCHECKED_TABLE
        .iter()
        .map(|&(pattern, reason)| (pattern.to_owned(), reason.to_owned()))
        .collect::<Vec<_>>();
    pinned.sort();

    assert_eq!(excused, pinned);

    // An entry that holds only for an empty file excuses less than one that
    // holds always; the wrong flag on either side changes what is excused.
    let conditional = central
        .defaults()
        .exclude
        .iter()
        .filter(|entry| entry.only_if_empty)
        .map(|entry| entry.path.to_string())
        .collect::<Vec<_>>();
    assert_eq!(conditional, ONLY_IF_EMPTY);
}

#[test]
fn a_marker_that_keeps_a_folder_is_excused_only_while_empty() {
    let central = Central::builtin().expect("what is compiled in");
    let plain = Declaration::parse("[repo]\n").expect("a declaration");
    let empty = Tree::new([path("assets/.gitkeep"), path("logs/.keep")])
        .with_empty([path("assets/.gitkeep"), path("logs/.keep")]);
    let filled = Tree::new([path("assets/.gitkeep"), path("logs/.keep")]);

    for marker in ["assets/.gitkeep", "logs/.keep"] {
        assert!(
            matches!(
                central.ruling(&plain, &path(marker), &empty),
                Ruling::Excluded { reason, .. } if reason.as_str() == MARKER
            ),
            "{marker} is empty"
        );
        // With content, or with nothing known about its content, it is a
        // file like any other.
        assert_eq!(
            central.ruling(&plain, &path(marker), &filled),
            Ruling::Checked,
            "{marker} holds content"
        );
    }
}

#[test]
fn a_tree_knows_only_its_own_files_as_empty() {
    let tree = Tree::new([path("assets/.gitkeep")])
        .with_empty([path("assets/.gitkeep"), path("elsewhere/.gitkeep")]);

    assert!(tree.is_empty_file(&path("assets/.gitkeep")));
    assert!(!tree.is_empty_file(&path("elsewhere/.gitkeep")));
    assert!(!Tree::default().is_empty_file(&path("assets/.gitkeep")));
}

#[test]
fn an_ada_specification_is_not_excused_as_a_drawing() {
    // `*.ads` stood among the defaults as "drawing". The extension is also the
    // one Ada specification files carry, so the line excused source code. It
    // is gone: such a file belongs in the check, and until the register knows
    // a check for it, phase 0 reports the gap instead of hiding it.
    let central = Central::builtin().expect("what is compiled in");
    let plain = Declaration::parse("[repo]\n").expect("a declaration");

    assert!(matches!(
        central.ruling(&plain, &path("src/buffers.ads"), &Tree::default()),
        Ruling::Checked
    ));
    // The neighbours stay excused, so the entry was removed and not the list.
    assert!(matches!(
        central.ruling(&plain, &path("data/inventory.db"), &Tree::default()),
        Ruling::Excluded { .. }
    ));
}

#[test]
fn a_line_break_in_a_refused_exclusion_is_written_as_an_escape() {
    // The message goes into a step's log, for a reader.
    for (exclusion, expected) in [
        (
            "[[exclude]]\npath = \"a\\n::warning::x\"\nreason = \"one\"\n\n\
             [[exclude]]\npath = \"a\\n::warning::x\"\nreason = \"two\"\n",
            "a\\n::warning::x stands twice under [[exclude]]",
        ),
        (
            "[[exclude]]\npath = \"**/a\\n::warning::x\"\nreason = \"one\"\n",
            "**/a\\n::warning::x takes a whole type or name out of the check",
        ),
        (
            "[[exclude]]\npath = \"a\\n::warning::x\"\nreason = \"one\"\nonly-if-empty = true\n",
            "a\\n::warning::x sets only-if-empty",
        ),
    ] {
        let message = Declaration::parse(&format!("[repo]\n\n{exclusion}"))
            .expect_err("refused")
            .to_string();
        assert!(message.starts_with(expected), "{message}");
        assert!(!message.contains('\n'), "{message}");
    }
}
