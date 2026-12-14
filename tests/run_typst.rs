//! The Typst check (`nebensound-repo run typst`): how its programs are called,
//! how what they print becomes findings, and the proxy that keeps Typst off
//! the network.
//!
//! The check as a whole, through `run`, is in `run.rs`; the cases of the
//! check show it on real documents through the tool.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::process::Command;

use nebensound_repo::run::typst::{self, Diagnostic, Judged, Offline, Reported, Said};

#[test]
fn a_document_is_compiled_on_its_own_into_the_folder_that_is_thrown_away() {
    let arguments = typst::arguments("docs", Path::new("/handed"), "docs/-main.typ");
    let expected: Vec<OsString> = [
        "--color",
        "never",
        "compile",
        "--root",
        "docs",
        "--ignore-system-fonts",
        "--font-path",
        "/handed/fonts",
        "--package-path",
        "/handed/packages",
        "--package-cache-path",
        "/handed/cache",
        "--diagnostic-format",
        "short",
        "--format",
        "pdf",
        "--",
        "docs/-main.typ",
        "/handed/document.pdf",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    assert_eq!(arguments, expected);
    assert_eq!(typst::TYPSTYLE, ["--check"]);
}

#[test]
fn a_compilation_takes_more_flags_and_another_output_and_keeps_every_limit() {
    let flags: Vec<OsString> = ["--creation-timestamp", "0"]
        .into_iter()
        .map(OsString::from)
        .collect();
    let arguments = typst::compiling(
        ".",
        Path::new("/handed"),
        "main.typ",
        &flags,
        Path::new("/handed/0.pdf"),
    );
    let expected: Vec<OsString> = [
        "--color",
        "never",
        "compile",
        "--root",
        ".",
        "--ignore-system-fonts",
        "--font-path",
        "/handed/fonts",
        "--package-path",
        "/handed/packages",
        "--package-cache-path",
        "/handed/cache",
        "--creation-timestamp",
        "0",
        "--diagnostic-format",
        "short",
        "--format",
        "pdf",
        "--",
        "main.typ",
        "/handed/0.pdf",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    assert_eq!(arguments, expected);
}

#[cfg(unix)]
#[test]
fn a_compilation_is_judged_and_a_finding_is_reported_once() {
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::{ExitStatus, Output};

    let output = |code: i32, stderr: &str| Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: Vec::new(),
        stderr: stderr.as_bytes().to_vec(),
    };
    let mut seen = BTreeSet::new();
    let part = "part.typ:1:0: error: unknown variable: y\n";
    let first = typst::judge("a.typ", &output(1, part), &[], &mut seen, "build");
    assert_eq!(
        first,
        Judged {
            passed: false,
            findings: vec![Reported {
                file: "part.typ".to_owned(),
                place: Some(("1".to_owned(), "1".to_owned())),
                message: "unknown variable: y".to_owned(),
            }],
        }
    );
    // It is annotated at its line and column.
    assert_eq!(first.findings[0].position(), Some(("1", Some("1"))));
    // The same diagnostic in another document fails it as well, and is not
    // reported again.
    let second = typst::judge("b.typ", &output(1, part), &[], &mut seen, "build");
    assert_eq!(
        second,
        Judged {
            passed: false,
            findings: Vec::new(),
        }
    );
    // A compilation without a diagnostic passes; one that asked the network,
    // or that ended in a way that does not fit, does not.
    assert_eq!(
        typst::judge("c.typ", &output(0, ""), &[], &mut seen, "build"),
        Judged {
            passed: true,
            findings: Vec::new(),
        }
    );
    let asked = typst::judge(
        "d.typ",
        &output(0, ""),
        &["CONNECT packages.typst.org:443 HTTP/1.1".to_owned()],
        &mut seen,
        "build",
    );
    assert!(!asked.passed);
    // A finding without a place is annotated at its file alone.
    assert_eq!(asked.findings[0].position(), None);
    assert_eq!(
        asked.findings,
        [Reported {
            file: "d.typ".to_owned(),
            place: None,
            message: typst::network(
                &["CONNECT packages.typst.org:443 HTTP/1.1".to_owned()],
                "build"
            ),
        }]
    );
    assert_eq!(
        typst::judge("e.typ", &output(2, ""), &[], &mut seen, "build"),
        Judged {
            passed: false,
            findings: vec![Reported {
                file: "e.typ".to_owned(),
                place: None,
                message: "Typst ended with exit status 2 although it printed no error, so its \
                          result cannot be trusted; its output stands in the log"
                    .to_owned(),
            }],
        }
    );
}

#[test]
fn typst_gets_the_proxy_and_nothing_else_of_its_kind() {
    let mut command = Command::new("typst");
    typst::isolate(&mut command, "http://127.0.0.1:9");
    let set: Vec<(String, Option<String>)> = command
        .get_envs()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect();
    for name in typst::PROXY {
        assert!(
            set.contains(&((*name).to_owned(), Some("http://127.0.0.1:9".to_owned()))),
            "{name}: {set:?}"
        );
    }
    assert!(
        set.contains(&("SOURCE_DATE_EPOCH".to_owned(), None)),
        "{set:?}"
    );
}

#[test]
fn a_font_file_is_known_by_its_extension_in_any_case() {
    for (path, font) in [
        ("fonts/Brand.ttf", true),
        ("Brand.OTF", true),
        ("a/b/collection.ttc", true),
        ("collection.Otc", true),
        ("web.woff2", false),
        ("ttf", false),
        ("fonts.ttf/readme", false),
        ("", false),
    ] {
        assert_eq!(typst::is_font(path), font, "{path:?}");
    }
}

#[test]
fn what_typst_prints_is_read_as_diagnostics() {
    for (line, read) in [
        (
            "docs/main.typ:3:8: error: unknown variable: today",
            Some(Diagnostic {
                place: Some(("docs/main.typ", "3", 9)),
                warning: false,
                message: "unknown variable: today",
            }),
        ),
        (
            "a: b.typ:1:0: warning: unknown font family: arial",
            Some(Diagnostic {
                place: Some(("a: b.typ", "1", 1)),
                warning: true,
                message: "unknown font family: arial",
            }),
        ),
        (
            "error: failed to write PDF file",
            Some(Diagnostic {
                place: None,
                warning: false,
                message: "failed to write PDF file",
            }),
        ),
        (
            "main.typ:1:99999999999999999999: error: far out",
            Some(Diagnostic {
                place: Some(("main.typ", "1", u64::MAX)),
                warning: false,
                message: "far out",
            }),
        ),
        // Anything else Typst prints.
        ("downloading @preview/cetz:0.3.4", None),
        ("main.typ:1:2: hint: try this", None),
        ("main.typ:x:2: error: no number", None),
        ("", None),
    ] {
        assert_eq!(typst::diagnostic(line), read, "{line:?}");
    }
}

#[test]
fn a_diagnostic_becomes_a_finding_that_says_what_the_check_adds() {
    let at = Some(("a.typ", "1", 1));
    let finding = |warning: bool, message: &str| {
        typst::finding(
            &Diagnostic {
                place: at,
                warning,
                message,
            },
            "check",
        )
    };
    assert_eq!(finding(false, "unknown variable: x"), "unknown variable: x");
    assert_eq!(
        finding(true, "no text within stars"),
        "no text within stars (a warning of Typst, which fails the check as an error does)"
    );
    assert_eq!(
        finding(true, "unknown font family: arial"),
        "unknown font family: arial; Typst has its own fonts here and the font files the unit \
         tracks, and none of the computer's: commit the font file to the unit (a warning of \
         Typst, which fails the check as an error does)"
    );
    assert_eq!(
        typst::network(
            &[
                "CONNECT packages.typst.org:443 HTTP/1.1".to_owned(),
                String::new(),
            ],
            "check"
        ),
        "imports a package, which Typst would fetch from the network, and the check fetches \
         nothing: Typst asked to reach packages.typst.org:443, an address it did not name, and \
         the request was refused before it left the computer"
    );
    // The build that compiles a document says so in its own words.
    assert_eq!(
        typst::finding(
            &Diagnostic {
                place: at,
                warning: true,
                message: "no text within stars",
            },
            "build",
        ),
        "no text within stars (a warning of Typst, which fails the build as an error does)"
    );
    assert_eq!(
        typst::network(
            &["CONNECT packages.typst.org:443 HTTP/1.1".to_owned()],
            "build"
        ),
        "imports a package, which Typst would fetch from the network, and the build fetches \
         nothing: Typst asked to reach packages.typst.org:443, and the request was refused \
         before it left the computer"
    );
}

#[test]
fn what_typstyle_prints_is_taken_apart() {
    let files = ["a.typ", "b c.typ"];
    for (line, said) in [
        ("Would reformat: a.typ", Some(Said::Unformatted("a.typ"))),
        (
            "Would reformat: b c.typ",
            Some(Said::Unformatted("b c.typ")),
        ),
        (
            "warn: Failed to parse a.typ. The source is erroneous.",
            Some(Said::Unparsed("a.typ")),
        ),
        // Not a file of the check, or not a line about one.
        ("Would reformat: other.typ", None),
        (
            "warn: Failed to parse other.typ. The source is erroneous.",
            None,
        ),
        ("warn: Failed to parse a.typ.", None),
        ("error: failed to read /x/a.typ", None),
        ("", None),
    ] {
        assert_eq!(typst::said(line, &files), said, "{line:?}");
    }
}

/// Sends `request` to the proxy and returns its answer.
fn ask(offline: &Offline, request: &[u8]) -> String {
    let address = offline.proxy();
    let mut stream = TcpStream::connect(address.trim_start_matches("http://")).unwrap();
    stream.write_all(request).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn the_proxy_refuses_every_request_and_notes_it() {
    let offline = Offline::start().unwrap();
    assert!(offline.proxy().starts_with("http://127.0.0.1:"));
    let refused = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    assert_eq!(
        ask(
            &offline,
            b"CONNECT packages.typst.org:443 HTTP/1.1\r\nHost: packages.typst.org:443\r\n\r\n"
        ),
        refused
    );
    assert_eq!(
        ask(&offline, b"GET http://example.org/ HTTP/1.1\r\n\r\n"),
        refused
    );
    // A connection that asks for nothing is noted as well.
    let address = offline.proxy();
    let mut silent = TcpStream::connect(address.trim_start_matches("http://")).unwrap();
    silent.shutdown(Shutdown::Write).unwrap();
    let mut answer = String::new();
    silent.read_to_string(&mut answer).unwrap();
    assert_eq!(answer, refused);
    assert_eq!(
        offline.finish(),
        [
            "CONNECT packages.typst.org:443 HTTP/1.1",
            "GET http://example.org/ HTTP/1.1",
            "",
        ]
    );

    // Stopped without being asked anything, also when it is only dropped.
    assert_eq!(Offline::start().unwrap().finish(), Vec::<String>::new());
    drop(Offline::start().unwrap());
}

#[test]
fn an_end_that_does_not_fit_is_said_in_words() {
    assert_eq!(typst::counted(0, "error"), "no error");
    assert_eq!(typst::counted(1, "file"), "1 file(s)");
    assert_eq!(typst::counted(3, "file"), "3 file(s)");
    assert_eq!(
        typst::unfit("Typst", "with exit status 2", "printed no error"),
        "Typst ended with exit status 2 although it printed no error, so its result cannot be \
         trusted; its output stands in the log"
    );
}
