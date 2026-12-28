//! The `PlatformIO` check (`nebensound-repo run platformio`): how the lint is
//! called and how what it gives becomes findings.
//!
//! The check as a whole, through `run`, is in `run.rs`; the cases of the check
//! show the real `PlatformIO` on real projects.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::ffi::OsString;
use std::path::Path;

use nebensound_repo::run::platformio::{self, Fault, Lint, Reported};

fn read(printed: &str) -> Lint {
    serde_json::from_str(&platformio::literal(printed)).expect("a result")
}

#[test]
fn the_lint_is_called_on_one_project() {
    let expected: Vec<OsString> = [
        "project",
        "config",
        "--lint",
        "--json-output",
        "--project-dir",
        "/repo/lamp",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    assert_eq!(platformio::arguments(Path::new("/repo/lamp")), expected);
}

#[test]
fn the_dictionary_python_writes_reads() {
    // As PlatformIO Core 6.2.0 prints it.
    let lint = read(
        "{'errors': [{'type': 'MissingSectionHeaderError', 'message': \"File contains no section \
         headers.\\nfile: '/repo/platformio.ini', line: 1\\n'platform = native\\\\n'\", \
         'lineno': 1, 'source': '/repo/platformio.ini'}], 'warnings': ['Ignore `a\"b`']}\n",
    );
    assert_eq!(
        lint,
        Lint {
            errors: vec![Fault {
                message: "File contains no section headers.\nfile: '/repo/platformio.ini', line: \
                          1\n'platform = native\\n'"
                    .to_owned(),
                source: Some("/repo/platformio.ini".to_owned()),
                lineno: Some(1),
            }],
            warnings: vec!["Ignore `a\"b`".to_owned()],
        }
    );
    assert_eq!(
        read("{'errors': [], 'warnings': []}"),
        Lint {
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    );
    // Every way Python writes a character it does not print.
    let lint = read(
        r"{'errors': [], 'warnings': ['\r\t\'\x07\u200b\U000e0001', '\ud800', '\xzz', 'äöü']}",
    );
    assert_eq!(
        lint.warnings,
        ["\r\t'\u{7}\u{200b}\u{e0001}", "\u{fffd}", "\u{fffd}", "äöü"]
    );
}

#[test]
fn what_is_no_result_does_not_read() {
    for printed in [
        "",
        "Error: no",
        "{'errors': []}",
        "{'errors': [], 'warnings': ['\\",
    ] {
        assert!(
            serde_json::from_str::<Lint>(&platformio::literal(printed)).is_err(),
            "{printed}"
        );
    }
}

#[test]
fn an_error_stands_in_the_file_it_names_and_a_warning_in_the_project_file() {
    let fault = |message: &str, source: Option<&str>, lineno| Fault {
        message: message.to_owned(),
        source: source.map(str::to_owned),
        lineno,
    };
    let lint = Lint {
        errors: vec![
            fault(
                "While reading from '/repo/lamp/platformio.ini'\n [line  4]",
                Some("/repo/lamp/platformio.ini"),
                Some(4),
            ),
            fault("Parsing error: x", Some("more.ini"), Some(2)),
            fault("Unknown environment names 'nano'", None, None),
        ],
        warnings: vec!["Ignore unknown configuration option `lib_dep`".to_owned()],
    };
    let reported = |file: &str, line: Option<&str>, message: &str| Reported {
        file: file.to_owned(),
        line: line.map(str::to_owned),
        message: message.to_owned(),
    };
    assert_eq!(
        platformio::findings(&lint, Path::new("/repo"), "lamp/platformio.ini"),
        [
            reported(
                "lamp/platformio.ini",
                Some("4"),
                "While reading from 'lamp/platformio.ini' [line 4]"
            ),
            reported("lamp/more.ini", Some("2"), "Parsing error: x"),
            reported(
                "lamp/platformio.ini",
                None,
                "Unknown environment names 'nano'"
            ),
            reported(
                "lamp/platformio.ini",
                None,
                "Ignore unknown configuration option `lib_dep` (a warning of PlatformIO, which \
                 fails the check as an error does)"
            ),
        ]
    );
}

#[test]
fn an_error_in_a_file_of_another_folder_stands_where_that_file_is() {
    let at = |project: &str, source: &str| {
        let lint = Lint {
            errors: vec![Fault {
                message: "Parsing error: x".to_owned(),
                source: Some(source.to_owned()),
                lineno: Some(2),
            }],
            warnings: Vec::new(),
        };
        let mut found = platformio::findings(&lint, Path::new("/repo"), project);
        assert_eq!(found.len(), 1);
        let found = found.remove(0);
        (found.file, found.line, found.message)
    };
    let two = Some("2".to_owned());
    let said = "Parsing error: x".to_owned();
    assert_eq!(
        at("lamp/platformio.ini", ".././shared/more.ini"),
        ("shared/more.ini".to_owned(), two.clone(), said.clone())
    );
    assert_eq!(
        at("platformio.ini", "/repo/shared/more.ini"),
        ("shared/more.ini".to_owned(), two, said)
    );
    for outside in ["../../more.ini", "/etc/more.ini"] {
        assert_eq!(
            at("lamp/platformio.ini", outside),
            (
                "lamp/platformio.ini".to_owned(),
                None,
                format!("in {outside}, outside the repository: Parsing error: x")
            )
        );
    }
}
