//! The shell check (`nebensound-repo run shell`): how a directive of
//! `ShellCheck` is read, and how what shfmt and `ShellCheck` print becomes
//! findings.
//!
//! The check as a whole, through `run`, is in `run.rs`; the cases of the
//! check show it on real scripts through the tool.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nebensound_repo::run::shell::{self, Comment, Report, Said};

#[test]
fn a_directive_that_disables_a_check_is_read_as_shellcheck_reads_it() {
    for (line, read) in [
        // With a reason after the next `#`, in any spacing ShellCheck takes.
        (
            "# shellcheck disable=SC2086 # the words are meant to split",
            Some((0, Some("the words are meant to split"))),
        ),
        (
            "#shellcheck disable=SC2086#split on purpose",
            Some((0, Some("split on purpose"))),
        ),
        (
            "  #  shellcheck   enable=all disable=SC2034,SC2086 # 2 reasons",
            Some((2, Some("2 reasons"))),
        ),
        ("\t# shellcheck disable=all # x", Some((1, Some("x")))),
        // Without one: none at all, an empty one, or one without a letter or
        // a digit.
        ("# shellcheck disable=SC2086", Some((0, None))),
        ("# shellcheck disable=SC2086 #", Some((0, None))),
        ("# shellcheck disable=SC2086 # -- ", Some((0, None))),
        // No directive that disables: another directive, another word, a
        // comment behind a command, or no comment.
        ("# shellcheck source=lib.sh", None),
        ("# shellcheck source=lib.sh # disable=SC1091", None),
        ("# ShellCheck disable=SC2086", None),
        ("# shellcheckdisable=SC2086", None),
        ("# shellcheck", None),
        ("echo $1 # shellcheck disable=SC2086", None),
        ("echo '# shellcheck disable=SC2086'", None),
        ("", None),
    ] {
        assert_eq!(shell::disabling(line), read, "{line:?}");
    }
}

#[test]
fn every_directive_without_a_reason_is_found_with_its_place() {
    let text = "#!/bin/sh\n\
                # shellcheck disable=SC2034 # set for the caller\n\
                x=1\n  \
                # shellcheck disable=SC2086  \n\
                echo $1\n\
                # shellcheck disable=SC2016 #\n\
                echo '$x'\n";
    assert_eq!(
        shell::unexplained(text),
        [
            (4, 3, "# shellcheck disable=SC2086"),
            (6, 1, "# shellcheck disable=SC2016 #"),
        ]
    );
    assert_eq!(shell::unexplained("#!/bin/sh\necho hi\n"), []);
    assert_eq!(
        shell::without_reason("# shellcheck disable=SC2086"),
        "'# shellcheck disable=SC2086' gives no reason why the check it disables does not hold \
         here. Write the reason behind it, on the same line: '# shellcheck disable=SC2086 # \
         <reason>'"
    );
}

#[test]
fn what_shfmt_prints_is_taken_apart() {
    let files = ["a.sh", "a.sh.sh", "b:c.sh"];
    for (line, said) in [
        ("a.sh", Some(Said::Unformatted("a.sh"))),
        ("a.sh.sh", Some(Said::Unformatted("a.sh.sh"))),
        ("b:c.sh", Some(Said::Unformatted("b:c.sh"))),
        (
            "a.sh:2:10: `then` must be followed by a statement list",
            Some(Said::Unreadable {
                file: "a.sh",
                line: "2",
                column: "10",
                message: "`then` must be followed by a statement list",
            }),
        ),
        (
            "b:c.sh:3:1: reached EOF: x",
            Some(Said::Unreadable {
                file: "b:c.sh",
                line: "3",
                column: "1",
                message: "reached EOF: x",
            }),
        ),
        // Not a file of the check, no number where one belongs, too few
        // parts, or no file at all.
        ("other.sh", None),
        ("other.sh:1:1: bad", None),
        ("a.sh:x:1: bad", None),
        ("a.sh:1:: bad", None),
        ("a.sh:1", None),
        ("a.sh:1:2", None),
        ("a.shx", None),
        ("", None),
    ] {
        assert_eq!(shell::said(line, &files), said, "{line:?}");
    }
}

#[test]
fn the_report_of_shellcheck_is_read_and_every_comment_is_a_finding() {
    let text = r#"{"comments":[{"file":"a.sh","line":2,"endLine":2,"column":12,"endColumn":14,"level":"info","code":2086,"message":"Double quote to prevent globbing and word splitting.","fix":null}]}"#;
    let report = shell::report(text).unwrap();
    assert_eq!(
        report,
        Report {
            comments: vec![Comment {
                file: "a.sh".to_owned(),
                line: 2,
                column: 12,
                level: "info".to_owned(),
                code: 2086,
                message: "Double quote to prevent globbing and word splitting.".to_owned(),
            }],
        }
    );
    assert_eq!(
        report.comments[0].finding(),
        "SC2086 (info): Double quote to prevent globbing and word splitting."
    );
    assert_eq!(
        shell::report("{\"comments\":[]}\n"),
        Some(Report { comments: vec![] })
    );
    for text in ["", "not json", "{}", "{\"comments\":[{}]}"] {
        assert_eq!(shell::report(text), None, "{text:?}");
    }
    assert_eq!(shell::SHFMT, ["--list", "--indent=2"]);
    assert_eq!(
        shell::SHELLCHECK,
        ["--norc", "--severity=style", "--format=json1"]
    );
}
