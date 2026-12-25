//! What a step of a workflow run hands the tool, and what the tool hands back.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::process::Command;

use nebensound_repo::console::Found;
use nebensound_repo::workflow::{self, Log};

/// The variables of a run, from pairs.
fn run(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// The token `0` 32 times.
#[expect(
    clippy::unnecessary_wraps,
    reason = "a token is drawn with the signature `console::Draw` gives"
)]
fn zeros() -> Result<[u8; 16], getrandom::Error> {
    Ok([0; 16])
}

/// The token [`zeros`] gives.
const TOKEN: &str = "00000000000000000000000000000000";

/// What a log printed, of a workflow run or not.
fn logged(workflow: bool, write: impl FnOnce(&mut Log<'_>)) -> String {
    let mut out = Vec::new();
    let mut log = Log::drawing(&mut out, workflow, zeros);
    write(&mut log);
    drop(log);
    String::from_utf8(out).unwrap()
}

#[test]
fn what_a_step_hands_the_tool_is_named_by_its_prefix() {
    for name in [
        "NEBENSOUND_PULL_REQUEST",
        "NEBENSOUND_TITLE",
        "NEBENSOUND_BODY",
        "NEBENSOUND_EVENT",
        "NEBENSOUND_REF",
        "NEBENSOUND_NAME",
    ] {
        assert!(workflow::handed_in(OsStr::new(name)), "{name}");
    }
    for name in ["XNEBENSOUND_", "NEBENSOUND", "GITHUB_STEP_SUMMARY", "PATH"] {
        assert!(!workflow::handed_in(OsStr::new(name)), "{name}");
    }
}

#[test]
fn a_variable_counts_only_when_it_is_set_and_not_empty() {
    let variables = run(&[("A", "x"), ("B", "")]);
    let read = |name: &str| variables.get(name).cloned();
    assert_eq!(workflow::given(&read, "A").as_deref(), Some("x"));
    assert_eq!(workflow::given(&read, "B"), None);
    assert_eq!(workflow::given(&read, "C"), None);
}

#[test]
fn outside_a_pull_request_only_a_run_on_main_resolves_versions() {
    for (event, reference, expected) in [
        // A pull request resolves its own versions, whatever its ref.
        ("pull_request", "refs/pull/7/merge", None),
        // Every run on main does, whatever started it.
        ("push", workflow::MAIN, None),
        ("schedule", workflow::MAIN, None),
        ("workflow_dispatch", workflow::MAIN, None),
        // A run on any other ref resolves none, and names the branch or tag.
        ("push", "refs/heads/pre", Some("pre")),
        ("push", "refs/heads/pre-x", Some("pre-x")),
        ("workflow_dispatch", "refs/heads/feature", Some("feature")),
        (
            "workflow_dispatch",
            "refs/tags/v1.2.3",
            Some("refs/tags/v1.2.3"),
        ),
        ("schedule", "refs/heads/mainline", Some("mainline")),
        // Outside a workflow run there is no event: the tool reads HEAD as
        // the line of main.
        ("", "refs/heads/pre", None),
    ] {
        let variables = run(&[("NEBENSOUND_EVENT", event), ("NEBENSOUND_REF", reference)]);
        let read = |name: &str| variables.get(name).cloned();
        assert_eq!(
            workflow::off_main(&read).as_deref(),
            expected,
            "{event} {reference}"
        );
    }
    assert_eq!(workflow::off_main(&|_| None), None);
    let event_only = |name: &str| (name == "NEBENSOUND_EVENT").then(|| "push".to_owned());
    assert_eq!(workflow::off_main(&event_only).as_deref(), Some(""));
}

#[test]
fn only_true_is_a_run_on_github_actions() {
    for (value, expected) in [("true", true), ("false", false), ("", false)] {
        let variables = run(&[("GITHUB_ACTIONS", value)]);
        let read = |name: &str| variables.get(name).cloned();
        assert_eq!(workflow::on_github(&read), expected, "{value}");
    }
    assert!(!workflow::on_github(&|_| None));
}

#[test]
fn the_pull_request_is_its_number_and_the_message_of_its_squash_merge() {
    let variables = run(&[
        ("NEBENSOUND_PULL_REQUEST", "17"),
        ("NEBENSOUND_TITLE", "fix: the title"),
        ("NEBENSOUND_BODY", "The description."),
    ]);
    let read = |name: &str| variables.get(name).cloned();
    let pull_request = workflow::pull_request(&read).unwrap().unwrap();
    assert_eq!(pull_request.number, 17);
    assert_eq!(pull_request.message, "fix: the title\n\nThe description.");

    // Without a description the message is the title alone.
    let variables = run(&[
        ("NEBENSOUND_PULL_REQUEST", "3"),
        ("NEBENSOUND_TITLE", "-fix: starts like an option"),
        ("NEBENSOUND_BODY", ""),
    ]);
    let read = |name: &str| variables.get(name).cloned();
    let pull_request = workflow::pull_request(&read).unwrap().unwrap();
    assert_eq!(pull_request.message, "-fix: starts like an option");

    // A run of no pull request names none.
    let variables = run(&[("NEBENSOUND_PULL_REQUEST", "")]);
    let read = |name: &str| variables.get(name).cloned();
    assert_eq!(workflow::pull_request(&read).unwrap(), None);
    assert_eq!(workflow::pull_request(&|_| None).unwrap(), None);

    for number in ["0", "x", "-1"] {
        let variables = run(&[("NEBENSOUND_PULL_REQUEST", number)]);
        let read = |name: &str| variables.get(name).cloned();
        let refusal = workflow::pull_request(&read).unwrap_err();
        assert!(
            refusal.contains("a whole number from 1") && refusal.contains(number),
            "{refusal}"
        );
    }
}

#[test]
fn outputs_go_to_the_file_of_the_step_and_nowhere_outside_a_run() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("output");
    fs::write(&file, "before=1\n").unwrap();
    let variables = run(&[("GITHUB_OUTPUT", file.to_str().unwrap())]);
    let read = |name: &str| variables.get(name).cloned();

    workflow::output(&read, &[("a", "1"), ("b", "two words")]).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "before=1\na=1\nb=two words\n"
    );

    // A line break would end the value early, so nothing is written.
    let refusal = workflow::output(&read, &[("c", "x"), ("d", "two\nlines")]).unwrap_err();
    assert!(refusal.contains("the output d"), "{refusal}");
    let refusal = workflow::output(&read, &[("e", "a\rb")]).unwrap_err();
    assert!(refusal.contains("the output e"), "{refusal}");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "before=1\na=1\nb=two words\n"
    );

    // Outside a run there is no file, and nothing to refuse.
    workflow::output(&|_| None, &[("a", "1")]).unwrap();

    // A file that cannot be written fails.
    let variables = run(&[("GITHUB_OUTPUT", dir.path().to_str().unwrap())]);
    let read = |name: &str| variables.get(name).cloned();
    let refusal = workflow::output(&read, &[("a", "1")]).unwrap_err();
    assert!(
        refusal.starts_with("the outputs of the step cannot be written to "),
        "{refusal}"
    );
}

#[test]
fn the_summary_is_appended_to_and_absent_outside_a_run() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("summary");
    let variables = run(&[("GITHUB_STEP_SUMMARY", file.to_str().unwrap())]);
    let read = |name: &str| variables.get(name).cloned();
    workflow::summary(&read, "one\n").unwrap();
    workflow::summary(&read, "two\n").unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n");

    workflow::summary(&|_| None, "nowhere\n").unwrap();

    let variables = run(&[("GITHUB_STEP_SUMMARY", dir.path().to_str().unwrap())]);
    let read = |name: &str| variables.get(name).cloned();
    let refusal = workflow::summary(&read, "x").unwrap_err();
    assert!(
        refusal.starts_with("the summary of the run cannot be written to "),
        "{refusal}"
    );
}

/// A finding of a call.
fn finding(error: bool, message: &str) -> Found {
    Found {
        error,
        message: message.to_owned(),
    }
}

#[test]
fn the_summary_lists_every_finding_with_its_place_and_the_errors_first() {
    assert_eq!(workflow::findings(&[]), "");
    // What a message holds starts nothing in Markdown, and a line break in it
    // starts no finding.
    assert_eq!(
        workflow::findings(&[
            finding(false, "a.md:3: long"),
            finding(true, "b|<b>.md: [x](y)\nerror: two\u{1b}"),
        ]),
        "\n### Findings\n\n1 error, 1 warning\n\n```text\n\
         error: b|<b>.md: [x](y)\n  error: two\\u{1b}\n\
         warning: a.md:3: long\n```\n"
    );
    // A fence in a message ends no block.
    assert_eq!(
        workflow::findings(&[finding(true, "a\n````\n# b")]),
        "\n### Findings\n\n1 error, 0 warnings\n\n`````text\nerror: a\n  ````\n  # b\n`````\n"
    );
}

/// The runner masks a secret in the summary only where it stands letter for
/// letter.
#[test]
fn a_secret_in_a_finding_stands_in_the_list_as_the_runner_looks_for_it() {
    for secret in ["ghs_AbC-12.xyz_9", "a+b/c==", "p*s'\"\\#s"] {
        // Also beside a character that is written out.
        let message = format!("the server answered: {secret}\u{1b}");
        let text = workflow::findings(&[finding(true, &message)]);
        assert!(text.contains(secret), "{text}");
    }
}

/// GitHub shows nothing of a summary that is too long, so the list ends
/// before that and says how much it leaves out.
#[test]
fn a_list_of_findings_that_would_be_too_long_says_what_it_leaves_out() {
    let long = "x".repeat(workflow::LISTED / 2);
    let last = finding(true, "short");
    let text = workflow::findings(&[finding(true, &long), finding(true, &long), last.clone()]);
    assert!(text.starts_with("\n### Findings\n\n3 errors, 0 warnings\n\n```text\nerror: xxx"));
    assert!(text.ends_with(
        "\nerror: short\n```\n\n1 finding is left out here, since the summary of a step is \
         limited. The log names every one.\n"
    ));
    assert!(text.len() < workflow::LISTED + 200);

    let text = workflow::findings(&vec![finding(true, &long); 4]);
    assert!(
        text.contains("\n3 findings are left out here, "),
        "{}",
        text.len()
    );
}

/// The call lists what it wrote as an annotation, at once or waiting, and no
/// notice; outside a run nothing is an annotation, and nothing is listed.
#[test]
fn the_findings_of_a_call_are_listed_when_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("summary");
    let variables = run(&[("GITHUB_STEP_SUMMARY", file.to_str().unwrap())]);
    let read = |name: &str| variables.get(name).cloned();
    let write = |log: &mut Log<'_>| {
        log.command("::warning file=a%2Cb.md::a,b.md: 50%25");
        log.command(&workflow::notice("A", "b"));
        log.line("::error::text of a program");
        log.error_on("c.md", "broken");
        assert!(workflow::list_findings(&read, log));
    };
    logged(false, write);
    assert!(!file.exists());
    logged(true, write);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "\n### Findings\n\n1 error, 1 warning\n\n```text\nerror: c.md: broken\n\
         warning: a,b.md: 50%\n```\n"
    );

    // A summary that cannot be written is one finding, however often the call
    // meets it.
    let variables = run(&[("GITHUB_STEP_SUMMARY", dir.path().to_str().unwrap())]);
    let read = |name: &str| variables.get(name).cloned();
    let text = logged(true, |log| {
        log.error("x");
        assert!(!workflow::list_findings(&read, log));
        assert!(!workflow::list_findings(&read, log));
    });
    assert_eq!(
        text.matches("::error::the summary of the run cannot be written to ")
            .count(),
        1,
        "{text}"
    );
}

#[test]
fn a_notice_is_escaped_the_way_the_runner_reads_it() {
    assert_eq!(
        workflow::notice("A: b, c", "50% of it\nand more"),
        "::notice title=A%3A b%2C c::50%25 of it%0Aand more"
    );
}

#[test]
fn a_log_writes_workflow_commands_in_a_run_and_plain_lines_elsewhere() {
    let write = |log: &mut Log<'_>| {
        log.command("::group::A group");
        log.lines("one\n::warning::two");
        log.error("broken");
        log.error_on("a/file", "broken there");
        log.command("::endgroup::");
    };
    assert_eq!(
        logged(true, write),
        format!(
            "::group::A group\n::stop-commands::{TOKEN}\none\n::warning::two\n::{TOKEN}::\n\
             ::error::broken\n::error file=a/file::a/file: broken there\n::endgroup::\n"
        )
    );
    assert_eq!(
        logged(false, write),
        "A group\none\n::warning::two\nerror: broken\na/file: error: broken there\n"
    );
}

#[test]
fn a_step_is_a_group_and_says_when_it_failed() {
    let text = logged(true, |log| {
        assert_eq!(log.step("Passes", |_| Some(1)), Some(1));
        assert_eq!(log.step("Fails", |_| None::<()>), None);
    });
    assert_eq!(
        text,
        format!(
            "::group::Passes\n::endgroup::\n::group::Fails\n::endgroup::\n::stop-commands::\
             {TOKEN}\nFails: failed\n::{TOKEN}::\n"
        )
    );
}

#[test]
fn a_program_streams_into_the_log_or_is_captured() {
    let text = logged(true, |log| {
        let mut command = Command::new("sh");
        command.args(["-c", "echo out; echo err >&2; printf 'cr\\r\\n'"]);
        assert!(log.stream(command, "sh"));
        let mut command = Command::new("sh");
        command.args(["-c", "exit 3"]);
        assert!(!log.stream(command, "sh"));
        assert!(!log.stream(Command::new("/nonexistent/program"), "nothing"));
    });
    assert!(text.contains("> sh -c echo out;"), "{text}");
    assert!(text.contains("\nout\n"), "{text}");
    assert!(text.contains("\nerr\n"), "{text}");
    assert!(text.contains("\ncr\n"), "{text}");
    assert!(
        text.contains("::error::nothing cannot be started: "),
        "{text}"
    );

    let text = logged(true, |log| {
        let mut command = Command::new("sh");
        command.args(["-c", "echo kept; echo said >&2"]);
        assert_eq!(log.capture(command, "sh").unwrap(), b"kept\n");
        let mut command = Command::new("sh");
        command.args(["-c", "echo lost; exit 2"]);
        assert_eq!(log.capture(command, "a failing sh"), None);
        assert_eq!(
            log.capture(Command::new("/nonexistent/program"), "nothing"),
            None
        );
    });
    assert!(text.contains("said\n"), "{text}");
    assert!(!text.contains("kept"), "{text}");
    assert!(text.contains("a failing sh failed ("), "{text}");
    assert!(
        text.contains("::error::nothing cannot be started: "),
        "{text}"
    );
}
