//! The check of the example of an environment file (`nebensound-repo run
//! dotenv`): the core of the format that every reader reads the same way,
//! each finding at its line and column, and the allowance of an older name.
//!
//! The check as a whole, through `run`, is in `run.rs`; the cases of the
//! check show the rules on real files through the tool.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nebensound_repo::run::dotenv::{self, Allowed, NAME_RULE};

/// What the check finds in a file, each as `line:column: message`.
fn found(bytes: &[u8]) -> Vec<String> {
    dotenv::judged(bytes)
        .findings
        .iter()
        .map(|finding| {
            let (line, column) = finding.position.expect("every finding has a place");
            format!("{line}:{column}: {}", finding.message)
        })
        .collect()
}

/// The start of each finding, up to the first `;`, `:` after the place, or
/// `.`, enough to tell the kinds apart.
fn kinds(text: &str) -> Vec<String> {
    found(text.as_bytes())
        .into_iter()
        .map(|finding| {
            let (place, message) = finding.split_once(": ").expect("a place");
            let end = message.find([';', '.']).unwrap_or(message.len());
            format!("{place}: {}", &message[..end])
        })
        .collect()
}

#[test]
fn every_form_a_line_may_have_passes() {
    let text = "# A comment\n\nURL=postgres://localhost:5432/app\nEMPTY=\nSINGLE='a # b \\ c'\n\
                DOUBLE=\"a # b\"\nQUOTED=\"\"\n_PRIVATE=1\nLEVEL_2=x\n#\n";
    assert_eq!(found(text.as_bytes()), Vec::<String>::new());
    assert_eq!(found(b""), Vec::<String>::new());
    assert_eq!(found(b"\n"), Vec::<String>::new());
    assert!(dotenv::judged(text.as_bytes()).allowed.is_empty());
}

#[test]
fn a_line_that_is_none_of_the_three_is_a_finding() {
    let none = "the line is no empty line, no comment with # as its first character, and no \
                assignment NAME=value";
    assert_eq!(
        found(b"just text\n  A=1\n=value\n \n"),
        [
            format!("1:1: {none}"),
            format!("2:1: {none}"),
            format!("3:1: {none}"),
            format!("4:1: {none}"),
        ]
    );
}

#[test]
fn a_name_in_another_form_cites_the_rule() {
    let finding = &found(b"databaseUrl=x\n")[0];
    assert!(
        finding.starts_with(&format!(
            "1:1: the name \"databaseUrl\" breaks {NAME_RULE}: "
        )),
        "{finding}"
    );
    assert!(
        finding.contains("\"# nebensound:allow(R0017) <reason>\""),
        "{finding}"
    );
    assert_eq!(NAME_RULE, "R0017 (environment-variable-names)");
    for name in ["2FA", "A-B", "ÄRGER", "a"] {
        assert_eq!(found(format!("{name}=x\n").as_bytes()).len(), 1, "{name}");
    }
    for name in ["_", "_A", "A1", "A_B_2"] {
        assert_eq!(
            found(format!("{name}=x\n").as_bytes()),
            Vec::<String>::new(),
            "{name}"
        );
    }
}

#[test]
fn every_kind_of_finding_on_a_line_is_reported() {
    assert_eq!(
        kinds("export A=1\nB =1\nC= 1\nD=\"1\nE='1' x\nF=a b\nG=a#b\nH=a\"b\"\nB=2\n"),
        [
            "1:1: export in front of an assignment is read by the shell and not by every other \
             reader",
            "2:2: white space between the name and =, which not every reader takes",
            "3:3: white space after =, which not every reader takes",
            "4:3: the value opens a quote (\") and does not close it on this line",
            "5:6: the value goes on after its closing quote, and readers differ in what they make \
             of the rest",
            "6:4: the value holds white space outside quotes, where readers differ in where it \
             ends",
            "7:4: the value holds # outside quotes, which some readers take as the start of a \
             comment",
            "8:4: the value holds a quote after its start, and readers differ in what it means \
             there",
            "9:1: \"B\" is assigned already on line 2, and readers differ in which value they keep",
        ]
    );
    // `export` with nothing to assign after it, and one line with several
    // findings, each at its column, counted in characters.
    assert_eq!(
        kinds("export A\nnäme = x y\n"),
        [
            "1:1: export in front of an assignment is read by the shell and not by every other \
             reader",
            "1:8: the line is no empty line, no comment with # as its first character, and no \
             assignment NAME=value",
            "2:5: white space between the name and =, which not every reader takes",
            "2:1: the name \"näme\" breaks R0017 (environment-variable-names): the name of an \
             environment variable holds only uppercase letters, digits and underscores, and does \
             not start with a digit",
            "2:7: white space after =, which not every reader takes",
            "2:9: the value holds white space outside quotes, where readers differ in where it \
             ends",
        ]
    );
    // A word that only starts with `export` is a name.
    assert_eq!(kinds("EXPORTED=1\n"), Vec::<String>::new());
}

#[test]
fn what_is_wrong_with_the_file_is_a_finding() {
    let not_utf8 = found(b"A=1\nB=caf\xe9\n");
    assert_eq!(not_utf8.len(), 1);
    assert!(
        not_utf8[0].starts_with("2:6: not a valid environment file: it is not UTF-8 ("),
        "{not_utf8:?}"
    );
    assert!(found(b"\xff").remove(0).starts_with("1:1: not a valid"));
    assert_eq!(
        kinds("\u{feff}A=1\n"),
        [
            "1:1: the file starts with a byte order mark, which not every reader passes over, so \
          the first name would carry it"
        ]
    );
    assert_eq!(
        kinds("A=1\nBé=22"),
        [
            "2:1: the name \"Bé\" breaks R0017 (environment-variable-names): the name of an \
             environment variable holds only uppercase letters, digits and underscores, and does \
             not start with a digit",
            "2:6: the last line has no line end, and a reader may drop it or join it to what \
             comes after",
        ]
    );
}

#[test]
fn an_allowance_lets_one_older_name_pass_and_is_listed() {
    let judged = dotenv::judged(
        b"# nebensound:allow(R0017) an older client reads it\nlegacyName=1\nlegacyName2=1\n",
    );
    assert_eq!(
        judged.allowed,
        [Allowed {
            line: 2,
            name: "legacyName".to_owned(),
            reason: "an older client reads it".to_owned(),
        }]
    );
    // It covers the one assignment below it, not the next.
    assert_eq!(judged.findings.len(), 1);
    assert_eq!(judged.findings[0].position, Some((3, 1)));
    // Every other rule of the line still holds.
    assert_eq!(
        kinds("#nebensound:allow(R0017) old\nold=a b\n"),
        ["2:6: the value holds white space outside quotes, where readers differ in where it ends"]
    );
}

#[test]
fn an_allowance_that_allows_nothing_or_gives_no_reason_is_a_finding() {
    let nothing = |why: &str| {
        format!(
            "nebensound:allow(R0017) lets nothing stay: {why}. Remove it, or move it onto the \
             line directly above the assignment of a name in another form than R0017 \
             (environment-variable-names) gives"
        )
    };
    let text = "# nebensound:allow(R0017) old\n\n# nebensound:allow(R0017) old\n# a comment\n\
                # nebensound:allow(R0017) old\nA=1\n# nebensound:allow(R0017) old\n";
    assert_eq!(
        found(text.as_bytes()),
        [
            format!(
                "1:1: {}",
                nothing("the line below is no assignment NAME=value")
            ),
            format!(
                "3:1: {}",
                nothing("the line below is no assignment NAME=value")
            ),
            format!(
                "5:1: {}",
                nothing(
                    "the name on the line below has the form of R0017 \
                     (environment-variable-names) already"
                )
            ),
            format!("7:1: {}", nothing("no line follows it")),
        ]
    );
    // One allowance above another allows nothing either.
    assert_eq!(
        kinds("# nebensound:allow(R0017) a\n# nebensound:allow(R0017) b\nold=1\n"),
        [
            "1:1: nebensound:allow(R0017) lets nothing stay: the line below is no assignment \
          NAME=value"
        ]
    );
    // Without a reason, the name below is no more allowed than without it.
    assert_eq!(
        found(b"# nebensound:allow(R0017) -->\nold=1\n"),
        [
            "1:3: allowance-without-reason: nebensound:allow(R0017) gives no reason why the name \
             below may stay in another form than R0017 (environment-variable-names) gives. Write \
             the reason behind it, on the same line"
                .to_owned(),
            "2:1: the name \"old\" breaks R0017 (environment-variable-names): the name of an \
             environment variable holds only uppercase letters, digits and underscores, and does \
             not start with a digit. Rename it, or allow an older name by itself with the comment \
             \"# nebensound:allow(R0017) <reason>\" directly above it"
                .to_owned(),
        ]
    );
    // An allowance for another rule, or the directive inside a longer word,
    // is a comment like any other. The first is written in two parts, so
    // that phase 0 does not read it as an allowance of this file.
    let other = concat!("# nebensound:", "allow(todo) x\nold=1\n");
    assert_eq!(
        kinds(&format!("{other}# xnebensound:allow(R0017) y\nOLD=1\n")).len(),
        1
    );
}

#[test]
fn text_before_the_equals_sign_that_is_not_one_word_is_no_name() {
    let none = "the line is no empty line, no comment with # as its first character, and no \
                assignment NAME=value";
    let nothing = "nebensound:allow(R0017) lets nothing stay: the line below is no assignment \
                   NAME=value. Remove it, or move it onto the line directly above the assignment \
                   of a name in another form than R0017 (environment-variable-names) gives";
    for word in ["MY NAME", "A\"B", "A'B", "A#B", "A\u{1b}B"] {
        assert_eq!(
            found(format!("{word}=x\n").as_bytes()),
            [format!("1:1: {none}")],
            "{word}"
        );
        let allowed = dotenv::judged(
            format!("# nebensound:allow(R0017) an older client\n{word}=x\n").as_bytes(),
        );
        assert!(allowed.allowed.is_empty(), "{word}");
        let found: Vec<String> = allowed
            .findings
            .iter()
            .map(|finding| finding.message.clone())
            .collect();
        // The line is judged before the allowance above it is.
        assert_eq!(found, [none, nothing], "{word}");
    }
    // A word in another form is still the question of R0017, and the
    // allowance answers it.
    for word in ["my.name", "my-name", "databaseUrl"] {
        let allowed = dotenv::judged(
            format!("# nebensound:allow(R0017) an older client\n{word}=x\n").as_bytes(),
        );
        assert_eq!(allowed.findings, [], "{word}");
        assert_eq!(allowed.allowed.len(), 1, "{word}");
    }
}

#[test]
fn line_ends_of_cr_lf_are_one_finding_at_the_first() {
    let crlf = "the line ends with CR LF, and the shell keeps the CR in the value while other \
                readers drop it; save the file with LF line ends";
    assert_eq!(
        found(b"# a comment\r\n\r\nA=b\r\nB=\"c\"\r\nC=\r\n"),
        [format!("1:12: {crlf}")]
    );
    // A CR at the end of a last line without a line end is no line end.
    assert_eq!(
        kinds("A=1\nB=2\r"),
        [
            "2:4: the value holds white space outside quotes, where readers differ in where it \
             ends",
            "2:5: the last line has no line end, and a reader may drop it or join it to what \
             comes after",
        ]
    );
    // One line with CR LF among lines with LF.
    assert_eq!(found(b"A=1\nB=2\r\n"), [format!("2:4: {crlf}")]);
}

#[test]
fn a_control_character_and_a_backslash_outside_single_quotes_are_findings() {
    let control = |code: &str| {
        format!(
            "the value holds the control character U+{code}, which some readers keep and others \
             drop or end the value at; write the value without it"
        )
    };
    let backslash = "the value holds a backslash outside single quotes, which some readers take \
                     as the start of an escape and others as it is; put the value in single \
                     quotes";
    assert_eq!(
        found(b"A=a\x1bb\nB=\"a\x00b\"\nC='a\x01b'\nD=a\\b\nE=\"abc\\\"\nF='a\\b'\nG=\"a\tb\"\n"),
        [
            format!("1:4: {}", control("001B")),
            format!("2:5: {}", control("0000")),
            format!("3:5: {}", control("0001")),
            format!("4:4: {backslash}"),
            format!("5:7: {backslash}"),
            format!("7:5: {}", control("0009")),
        ]
    );
    // A tab outside quotes is white space first.
    assert_eq!(
        kinds("A=a\tb\n"),
        ["1:4: the value holds white space outside quotes, where readers differ in where it ends"]
    );
}
