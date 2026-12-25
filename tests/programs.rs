//! The programs the checks and builds call, and the runtimes they run on:
//! pinned, with a download per platform and its digest.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nebensound_repo::names::{CheckName, ProgramName};
use nebensound_repo::programs::{
    Algorithm, Digest, Installer, Platform, Program, at_least, is_version,
};
use nebensound_repo::register::{Register, RegisterError};

fn builtin() -> Register {
    Register::builtin().expect("the register this crate was built with")
}

fn refuses(source: &str) -> String {
    match Register::parse(source) {
        Ok(_) => panic!("expected this register to be refused, and it was accepted"),
        Err(error) => error.to_string(),
    }
}

fn names(list: &[(&ProgramName, &Program)]) -> Vec<String> {
    list.iter().map(|(name, _)| name.to_string()).collect()
}

fn check(name: &str) -> CheckName {
    CheckName::new(name).expect("a name")
}

#[test]
fn every_check_with_a_building_block_names_the_programs_it_calls() {
    let register = builtin();
    for (name, programs) in [
        ("asciidoc", &["asciidoctor"][..]),
        ("cpp", &["clang-format", "cmake", "ninja"]),
        ("css", &["prettier", "stylelint"]),
        ("dockerfile", &["dockerfmt", "hadolint"]),
        ("html", &["lychee", "prettier"]),
        ("json", &["prettier"]),
        ("markdown", &["lychee", "markdownlint", "prettier"]),
        ("python", &["coverage", "pyright", "ruff", "uv"]),
        ("rust", &["cargo-deny", "cargo-llvm-cov"]),
        ("shell", &["shellcheck", "shfmt"]),
        ("toml", &["taplo"]),
        ("typst", &["typst", "typstyle"]),
        ("yaml", &["actionlint", "prettier"]),
    ] {
        assert_eq!(
            names(&register.programs_of(&[check(name)])),
            programs,
            "{name}"
        );
    }
    // Each program once, in name order, whichever checks call it.
    assert_eq!(
        names(&register.programs_of(&[check("yaml"), check("json"), check("python")])),
        [
            "actionlint",
            "coverage",
            "prettier",
            "pyright",
            "ruff",
            "uv"
        ]
    );
}

#[test]
fn every_program_is_pinned_to_the_version_its_building_block_installs() {
    let register = builtin();
    for (name, version, runtime) in [
        ("actionlint", "1.7.12", None),
        ("asciidoctor", "4.4.0", Some(("node", "20.0.0"))),
        ("asciidoctor-pdf", "2.3.28", Some(("ruby", "3.2.0"))),
        ("cargo-deny", "0.22.2", None),
        ("cargo-llvm-cov", "0.9.0", None),
        ("clang-format", "23.1.5", None),
        ("cmake", "4.5.1", None),
        ("coverage", "7.17.4", Some(("python", "3.11.0"))),
        ("dockerfmt", "1.0.0", None),
        ("esphome", "2026.12.2", Some(("python", "3.12.0"))),
        ("hadolint", "2.15.1", None),
        ("lychee", "0.24.2", None),
        ("markdownlint", "0.41.1", Some(("node", "22.0.0"))),
        ("ninja", "1.13.2", None),
        ("platformio", "6.2.0", Some(("python", "3.9.0"))),
        ("prettier", "3.9.6", Some(("node", "14.0.0"))),
        ("pyright", "1.1.414", Some(("node", "14.0.0"))),
        ("ruff", "0.17.6", None),
        ("shellcheck", "0.12.0", None),
        ("shfmt", "3.15.0", None),
        ("stylelint", "18.0.0", Some(("node", "22.22.2"))),
        ("taplo", "0.10.0", None),
        ("trivy", "0.76.2", None),
        ("typst", "0.15.1", None),
        ("typstyle", "0.15.4", None),
        ("uv", "0.13.9", None),
    ] {
        let program = &register.program[&ProgramName::new(name).expect("a name")];
        assert_eq!(program.version, version, "{name}");
        assert_eq!(
            program.runtime.as_ref().map(ToString::to_string).as_deref(),
            runtime.map(|(runtime, _)| runtime),
            "{name}"
        );
        assert_eq!(
            program.runtime_minimum.as_deref(),
            runtime.map(|(_, minimum)| minimum),
            "{name}"
        );
        // markdownlint, Asciidoctor and Asciidoctor PDF are libraries, with
        // no command.
        let command =
            (!matches!(name, "markdownlint" | "asciidoctor" | "asciidoctor-pdf")).then_some(name);
        assert_eq!(program.command.as_deref(), command, "{name}");
        let every = program.download.contains_key(&Platform::Any);
        assert_eq!(every, runtime.is_some(), "{name}");
        for (platform, download) in &program.download {
            assert!(download.url.starts_with("https://"), "{name} {platform}");
            assert!(download.url.contains(version), "{name} {platform}");
        }
    }
    assert_eq!(register.program.len(), 26);

    let runtimes: Vec<(String, String, Installer)> = register
        .runtime
        .iter()
        .map(|(name, runtime)| (name.to_string(), runtime.version.clone(), runtime.installer))
        .collect();
    assert_eq!(
        runtimes,
        [
            ("node".to_owned(), "24.22.3".to_owned(), Installer::Npm),
            ("python".to_owned(), "3.14.10".to_owned(), Installer::Pip),
            ("ruby".to_owned(), "3.3.8".to_owned(), Installer::Gem),
        ]
    );
}

#[test]
fn a_program_brings_the_companions_it_needs_and_no_other() {
    let register = builtin();
    // Stylelint brings the configurations the pipeline's default extends and
    // the syntax it reads SCSS with, Asciidoctor its library, ESPHome the two
    // packages it needs that have no wheel, and Asciidoctor PDF every gem it
    // depends on; no other program brings anything.
    for (name, program) in &register.program {
        // Asciidoctor PDF brings its gems: see the test of its own.
        if name.as_str() == "asciidoctor-pdf" {
            continue;
        }
        let companions: Vec<(&str, &str)> = program
            .companions
            .iter()
            .map(|companion| (companion.name.as_str(), companion.version.as_str()))
            .collect();
        let expected: &[(&str, &str)] = match name.as_str() {
            "stylelint" => &[
                ("stylelint-config-standard", "41.0.0"),
                ("stylelint-config-standard-scss", "18.0.0"),
                ("postcss-scss", "4.0.9"),
            ],
            "asciidoctor" => &[("@asciidoctor/core", "4.4.0")],
            "esphome" => &[("crcmod", "1.7"), ("esptool", "5.7.0")],
            _ => &[],
        };
        assert_eq!(companions, expected, "{name}");
        for companion in &program.companions {
            let download = companion.download();
            assert_eq!(download.executable, None);
            // PyPI states a SHA-256, npm a SHA-512.
            if name.as_str() == "esphome" {
                let source = format!("/{}-{}.tar.gz", companion.name, companion.version);
                assert!(download.url.starts_with("https://files.pythonhosted.org/"));
                assert!(download.url.ends_with(&source));
                assert_eq!(download.digest.algorithm(), Algorithm::Sha256);
                continue;
            }
            assert!(download.url.starts_with("https://registry.npmjs.org/"));
            assert!(
                download
                    .url
                    .ends_with(&format!("-{}.tgz", companion.version))
            );
            assert_eq!(download.digest.algorithm(), Algorithm::Sha512);
        }
    }
}

/// The smallest register with one program on a runtime and one with builds.
const SOUND: &str = r#"
[version]
[build]
[target]
[preset]
[ecosystem]
[check.json]
extensions = [".json"]
programs = ["tool", "package"]

[program.tool]
version = "1.2.3"
command = "tool"
[program.tool.download.linux-x86_64]
url = "https://example.org/tool.tar.gz"
digest = "sha256:0000000000000000000000000000000000000000000000000000000000000000"
executable = "tool"

[program.package]
version = "4.5.6"
command = "package"
runtime = "rt"
runtime-minimum = "7.0.0"
[program.package.download.any]
url = "https://example.org/package.tgz"
digest = "sha256:0000000000000000000000000000000000000000000000000000000000000000"

[runtime.rt]
title = "A runtime"
version = "7.8.9"
commands = ["rt"]
installer = "npm"
[runtime.rt.download.macos-aarch64]
url = "https://example.org/rt.zip"
digest = "sha256:0000000000000000000000000000000000000000000000000000000000000000"
executable = "rt/bin/rt"
"#;

#[test]
fn a_sound_register_reads_with_its_defaults() {
    let register = Register::parse(SOUND).expect("a sound register");
    let tool = &register.program[&ProgramName::new("tool").expect("a name")];
    assert_eq!(tool.version_args, ["--version"]);
    assert_eq!(tool.runtime, None);
    let rt = register.runtime.values().next().expect("one runtime");
    assert_eq!(rt.version_args, ["--version"]);
    assert_eq!(rt.title, "A runtime");
}

#[test]
fn a_program_or_runtime_that_does_not_fit_is_refused() {
    assert!(Register::parse(SOUND).is_ok());

    let message = refuses(&SOUND.replace(
        "programs = [\"tool\", \"package\"]",
        "programs = [\"missing\"]",
    ));
    assert!(
        message.contains("refers to the program \"missing\""),
        "{message}"
    );

    let message = refuses(&SOUND.replace("runtime = \"rt\"", "runtime = \"missing\""));
    assert!(
        message.contains("refers to the runtime \"missing\""),
        "{message}"
    );

    let message = refuses(&SOUND.replace("version = \"1.2.3\"", "version = \"1.2\""));
    assert_eq!(
        message,
        "tool pins \"1.2\", and a version here is three numbers, such as 1.2.3"
    );
    assert!(matches!(
        Register::parse(&SOUND.replace("version = \"7.8.9\"", "version = \"latest\"")),
        Err(RegisterError::Version { .. })
    ));

    for (from, to, problem) in [
        (
            "[program.package.download.any]",
            "[program.package.download.linux-x86_64]",
            "package runs on a runtime, so it has one download, for `any`, and names no \
             executable",
        ),
        (
            "url = \"https://example.org/package.tgz\"",
            "url = \"https://example.org/package.tgz\"\nexecutable = \"package\"",
            "package runs on a runtime",
        ),
        (
            "[program.tool.download.linux-x86_64]",
            "[program.tool.download.any]",
            "tool has a download for `any`, which only a program on a runtime has",
        ),
        (
            "executable = \"tool\"\n",
            "",
            "tool has a build that names no executable",
        ),
        (
            "[runtime.rt.download.macos-aarch64]",
            "[runtime.rt.download.any]",
            "rt has a download for `any`, which only a program on a runtime has",
        ),
    ] {
        let message = refuses(&SOUND.replace(from, to));
        assert!(message.starts_with(problem), "{message}");
    }

    let message = refuses(
        "[version]\n[build]\n[target]\n[preset]\n[ecosystem]\n[check.json]\nextensions = \
         [\".json\"]\n[program.bare]\nversion = \"1.0.0\"\ncommand = \"bare\"\ndownload = {}\n",
    );
    assert_eq!(message, "bare has no download");

    // A companion is pinned like its program, and only a program on a runtime
    // has one: its installer puts it beside the program.
    let companion = "[[program.package.companion]]\nname = \"extra\"\nversion = \"1.0.0\"\n\
                     url = \"https://example.org/extra.tgz\"\ndigest = \"sha256:\
                     0000000000000000000000000000000000000000000000000000000000000000\"\n";
    assert!(Register::parse(&format!("{SOUND}{companion}")).is_ok());
    let version = |version: &str| format!("{SOUND}{}", companion.replace("1.0.0", version));
    assert!(Register::parse(&version("1.7")).is_ok());
    for loose in ["1", "1.", "1.x", ">=1.7", ""] {
        assert_eq!(
            refuses(&version(loose)),
            "the companion extra of package pins no version of numbers between dots, such as 1.7 \
             or 1.2.3",
            "{loose}"
        );
    }
    let message = refuses(&format!(
        "{SOUND}{}",
        companion.replace("program.package.", "program.tool.")
    ));
    assert_eq!(
        message,
        "tool names a companion, and only a program on a runtime has one"
    );

    let message = refuses(&SOUND.replace("installer = \"npm\"", "installer = \"cargo\""));
    assert!(message.contains("unknown variant"), "{message}");
    let message = refuses(&SOUND.replace(
        "[runtime.rt.download.macos-aarch64]",
        "[runtime.rt.download.amiga-m68k]",
    ));
    assert!(message.contains("unknown variant"), "{message}");
}

#[test]
fn a_digest_names_its_algorithm_and_has_its_length() {
    let hex256 = "ab".repeat(32);
    let digest = Digest::new(&format!("sha256:{hex256}")).expect("a digest");
    assert_eq!(digest.algorithm(), Algorithm::Sha256);
    assert_eq!(digest.hex(), hex256);
    assert_eq!(digest.to_string(), format!("sha256:{hex256}"));
    let digest = Digest::new(&format!("sha512:{}", "0".repeat(128))).expect("a digest");
    assert_eq!(digest.algorithm().as_str(), "sha512");

    for (value, problem) in [
        ("abc", "it reads <algorithm>:<digits>"),
        ("md5:abc", "the algorithm is sha256 or sha512"),
        ("sha256:abc", "sha256 has 64 lowercase hexadecimal digits"),
        (
            &format!("sha256:{}", "AB".repeat(32)),
            "sha256 has 64 lowercase hexadecimal digits",
        ),
        (
            &format!("sha512:{hex256}"),
            "sha512 has 128 lowercase hexadecimal digits",
        ),
    ] {
        let message = Digest::new(value).expect_err("refused");
        assert!(message.ends_with(problem), "{message}");
    }

    let message = refuses(&SOUND.replacen(
        "digest = \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"",
        "digest = \"sha256:0\"",
        1,
    ));
    assert!(message.contains("is no digest"), "{message}");

    // A digest is a string in the first place.
    let message = refuses(&SOUND.replacen(
        "digest = \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"",
        "digest = 4",
        1,
    ));
    assert!(message.contains("invalid type"), "{message}");
}

#[test]
fn a_platform_is_an_operating_system_and_an_architecture() {
    for (os, arch, key, windows) in [
        ("linux", "x86_64", "linux-x86_64", false),
        ("linux", "aarch64", "linux-aarch64", false),
        ("macos", "x86_64", "macos-x86_64", false),
        ("macos", "aarch64", "macos-aarch64", false),
        ("windows", "x86_64", "windows-x86_64", true),
        ("windows", "aarch64", "windows-aarch64", true),
    ] {
        let platform = Platform::of(os, arch).expect("a platform the register knows");
        assert_eq!(platform.as_str(), key);
        assert_eq!(platform.to_string(), key);
        assert_eq!(platform.is_windows(), windows);
    }
    assert_eq!(Platform::of("freebsd", "x86_64"), None);
    assert_eq!(Platform::of("linux", "riscv64"), None);
    assert_eq!(Platform::Any.as_str(), "any");
    assert!(!Platform::Any.is_windows());
}

#[test]
fn a_version_is_three_numbers() {
    assert!(is_version("1.2.3"));
    assert!(is_version("24.22.3"));
    assert!(!is_version("1.2"));
    assert!(!is_version("1.2.3.4"));
    assert!(!is_version("1..3"));
    assert!(!is_version("v1.2.3"));
    assert!(!is_version("+1.2.3"));
    assert_eq!(Installer::Npm.to_string(), "npm");
    assert_eq!(Installer::Pip.to_string(), "pip");
    assert_eq!(Installer::Gem.to_string(), "gem");
}

#[test]
fn a_version_is_compared_number_by_number() {
    for (version, floor, later) in [
        ("3.11.0", "3.11.0", true),
        ("3.14.10", "3.11.0", true),
        ("3.9.19", "3.11.0", false),
        ("3.10.0", "3.9.99", true),
        ("24.22.3", "22.0.0", true),
        ("4.1.0", "4.2.0", false),
        ("4.2.1", "4.2.0", true),
        ("4.2.0", "4.2.1", false),
        // Not three numbers that fit in 64 bits: nothing to compare.
        ("3.11", "3.11.0", false),
        ("3.11.0", "3.11", false),
        ("99999999999999999999.0.0", "1.0.0", false),
        ("1.0.0", "99999999999999999999.0.0", false),
    ] {
        assert_eq!(at_least(version, floor), later, "{version} >= {floor}");
    }
}

#[test]
fn a_program_on_a_runtime_names_the_lowest_version_it_runs_on() {
    for (from, to, problem) in [
        (
            "runtime-minimum = \"7.0.0\"\n",
            "",
            "package runs on a runtime, so it names the lowest version of it that it runs on \
             (`runtime-minimum`)"
                .to_owned(),
        ),
        (
            "command = \"tool\"\n",
            "command = \"tool\"\nruntime-minimum = \"1.0.0\"\n",
            "tool names a `runtime-minimum`, and runs on no runtime".to_owned(),
        ),
        (
            "runtime-minimum = \"7.0.0\"",
            "runtime-minimum = \"8.0.0\"",
            "package needs rt 8.0.0 or later, and the register pins rt 7.8.9".to_owned(),
        ),
        (
            "runtime-minimum = \"7.0.0\"",
            "runtime-minimum = \"7.8.10\"",
            "package needs rt 7.8.10 or later, and the register pins rt 7.8.9".to_owned(),
        ),
        (
            "runtime-minimum = \"7.0.0\"",
            "runtime-minimum = \"7\"",
            "the `runtime-minimum` of package pins \"7\", and a version here is three \
             numbers, such as 1.2.3"
                .to_owned(),
        ),
    ] {
        assert_eq!(refuses(&SOUND.replace(from, to)), problem);
    }
    assert!(matches!(
        Register::parse(
            &SOUND.replace("runtime-minimum = \"7.0.0\"", "runtime-minimum = \"9.0.0\"")
        ),
        Err(RegisterError::Minimum { .. })
    ));
    // The pinned runtime itself is the highest a program may need.
    assert!(
        Register::parse(
            &SOUND.replace("runtime-minimum = \"7.0.0\"", "runtime-minimum = \"7.8.9\"")
        )
        .is_ok()
    );
}

#[test]
fn a_runtime_without_a_build_comes_from_the_computer_alone() {
    // Ruby has no build to pin; a runtime with one still has to fit it.
    let ruby =
        &builtin().runtime[&nebensound_repo::names::RuntimeName::new("ruby").expect("a name")];
    assert!(ruby.download.is_empty());
    assert_eq!(ruby.installer, Installer::Gem);
    let without = SOUND.replace(
        "[runtime.rt.download.macos-aarch64]\nurl = \"https://example.org/rt.zip\"\n\
         digest = \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"\n\
         executable = \"rt/bin/rt\"\n",
        "",
    );
    assert_ne!(without, SOUND);
    let register = Register::parse(&without).expect("a runtime from the computer alone");
    assert!(
        register
            .runtime
            .values()
            .all(|runtime| runtime.download.is_empty())
    );
}

#[test]
fn asciidoctor_pdf_brings_every_gem_it_depends_on_from_rubygems() {
    let register = builtin();
    let program = &register.program[&ProgramName::new("asciidoctor-pdf").expect("a name")];
    let companions: Vec<(&str, &str)> = program
        .companions
        .iter()
        .map(|companion| (companion.name.as_str(), companion.version.as_str()))
        .collect();
    assert_eq!(
        companions,
        [
            ("addressable", "2.10.0"),
            ("afm", "1.0.1"),
            ("Ascii85", "2.0.2"),
            ("asciidoctor", "2.0.26"),
            ("concurrent-ruby", "1.3.8"),
            ("css_parser", "1.22.0"),
            ("hashery", "2.2.2"),
            ("matrix", "0.4.3"),
            ("pdf-core", "0.9.0"),
            ("pdf-reader", "2.16.0"),
            ("polyglot", "0.3.5"),
            ("prawn", "2.4.0"),
            ("prawn-icon", "3.0.0"),
            ("prawn-svg", "0.34.2"),
            ("prawn-table", "0.2.2"),
            ("prawn-templates", "0.1.2"),
            ("public_suffix", "7.1.0"),
            ("rexml", "3.4.7"),
            ("treetop", "1.6.18"),
            ("ttfunk", "1.7.0"),
        ]
    );
    // Gems come from RubyGems, by the SHA-256 it states for each file.
    for companion in &program.companions {
        assert_eq!(
            companion.url,
            format!(
                "https://rubygems.org/downloads/{}-{}.gem",
                companion.name, companion.version
            )
        );
        assert_eq!(companion.digest.algorithm(), Algorithm::Sha256);
    }
}
