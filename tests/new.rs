//! `new`: a repository created on GitHub and its adoption pull request
//! opened, with stand-ins for gh and for the network side of Git.
//!
//! gh is a stand-in that answers each call from a file of the case, writes
//! down how it was called, and on the creation makes a bare repository on
//! disk, whose path it answers as the address to clone. Git is the real one,
//! started through a stand-in that can refuse the n-th call of a subcommand
//! or do something after it, as a case says. Nothing reaches GitHub.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use nebensound_repo::audience::Visibility;
use nebensound_repo::init::answers::Licence;
use nebensound_repo::init::{Answer, Answers, answers};
use nebensound_repo::new::{self, Address, Call, Ended, MERGE_SETTINGS};
use nebensound_repo::output::Output;
use nebensound_repo::register::{BUILTIN_DEFAULTS, BUILTIN_REGISTER};
use support::program::executable;
use support::{call_with, central};
use tempfile::TempDir;

/// gh: each call answered from the files of the case.
const GH: &str = r#"#!/bin/sh
dir="${0%/*}"
echo "gh $*" >> "$dir/log"
case "$*" in
  "api --include user") key=user ;;
  "api user/memberships/orgs/"*) key=membership ;;
  "api orgs/"*) key=organization ;;
  "api -X POST user/repos "*|"api -X POST orgs/"*) key=create ;;
  "api -X PATCH repos/"*) key=patch ;;
  "api -X POST repos/"*) key=pulls ;;
  "api repos/"*) if [ -e "$dir/created" ]; then key=repository; else key=absent; fi ;;
  *) echo "the stand-in of gh does not know: $*" >&2; exit 64 ;;
esac
if [ -e "$dir/fail-$key" ]; then
  while IFS= read -r line || [ -n "$line" ]; do echo "$line" >&2; done < "$dir/fail-$key"
  exit 1
fi
if [ "$key" = create ]; then
  : > "$dir/created"
  "$dir/git" init --quiet --bare "$dir/remote.git" || exit 1
fi
if [ -e "$dir/answer-$key" ]; then
  while IFS= read -r line || [ -n "$line" ]; do printf '%s\n' "$line"; done < "$dir/answer-$key"
fi
"#;

/// Git: the real one, unless the case refuses the n-th call of a
/// subcommand (`fail-git-<subcommand>-<n>`); after the n-th call it runs
/// what `after-<subcommand>-<n>` says, with `$folder` and `$real`. It writes
/// down each call, with `GIT_TERMINAL_PROMPT`, in `git-log`.
const GIT: &str = r#"#!/bin/sh
dir="${0%/*}"
real='REAL'
echo "git $* (prompt $GIT_TERMINAL_PROMPT)" >> "$dir/git-log"
skip=; sub=; folder=
for arg in "$@"; do
  if [ -n "$skip" ]; then
    if [ "$skip" = C ]; then folder="$arg"; fi
    skip=; continue
  fi
  case "$arg" in -C) skip=C; continue ;; -c) skip=c; continue ;; esac
  sub="$arg"; break
done
count=0
if [ -e "$dir/count-$sub" ]; then read -r count < "$dir/count-$sub"; fi
count=$((count + 1))
echo "$count" > "$dir/count-$sub"
if [ -e "$dir/fail-git-$sub-$count" ]; then
  while IFS= read -r line || [ -n "$line" ]; do echo "$line" >&2; done < "$dir/fail-git-$sub-$count"
  exit 1
fi
"$real" "$@" || exit $?
if [ -e "$dir/after-$sub-$count" ]; then . "$dir/after-$sub-$count"; fi
"#;

/// The answer of `gh api --include user`: the headers, with the scopes of a
/// classic token, and the account.
const USER: &str = "HTTP/2.0 200 OK\nContent-Type: application/json\r\nX-Oauth-Scopes: gist, \
                    repo, workflow\r\n\r\n{\"login\":\"someone\"}";

/// A purpose, so that the README holds no marker.
const PURPOSE: &str = "Reads the sensors of the workshop.";

/// A released version of the tool, so that the caller holds no marker.
const VERSION: &str = "0.0.84";

/// The merge settings as GitHub gives them back once they are set.
fn settings_read_back() -> String {
    let fields: Vec<String> = [
        ("allow_squash_merge", "true"),
        ("squash_merge_commit_title", "\"PR_TITLE\""),
        ("squash_merge_commit_message", "\"PR_BODY\""),
        ("allow_merge_commit", "true"),
        ("merge_commit_title", "\"PR_TITLE\""),
        ("merge_commit_message", "\"PR_BODY\""),
        ("delete_branch_on_merge", "true"),
        ("allow_rebase_merge", "true"),
    ]
    .iter()
    .map(|(name, value)| format!("\"{name}\":{value}"))
    .collect();
    format!("{{{}}}", fields.join(","))
}

/// The real Git, as the stand-in starts it.
fn real_git() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("git"))
        .find(|path| path.is_file())
        .expect("git is installed")
}

/// One case: a folder with the stand-ins, the answers of gh, the Git
/// configuration of the person, and the folder `new` clones into.
struct Scene {
    dir: TempDir,
}

impl Scene {
    fn new() -> Self {
        let scene = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        executable(&scene.bin().join("gh"), GH);
        executable(
            &scene.bin().join("git"),
            GIT.replace("REAL", &real_git().display().to_string()),
        );
        scene.write("answer-user", USER);
        scene.write(
            "answer-membership",
            "{\"state\":\"active\",\"role\":\"admin\"}",
        );
        scene.write(
            "answer-create",
            &format!(
                "{{\"html_url\":\"https://github.com/example/demo\",\"clone_url\":\"{}\"}}",
                scene.remote().display()
            ),
        );
        scene.write("answer-patch", "{}");
        scene.write("answer-repository", &settings_read_back());
        scene.write(
            "answer-pulls",
            "{\"html_url\":\"https://github.com/example/demo/pull/1\"}",
        );
        scene.write("fail-absent", "gh: Not Found (HTTP 404)");
        fs::write(
            scene.dir.path().join("gitconfig"),
            "[user]\n\tname = Someone\n\temail = someone@example.org\n",
        )
        .unwrap();
        scene
    }

    /// Where the stand-ins and their files lie.
    fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    /// The repository on "GitHub".
    fn remote(&self) -> PathBuf {
        self.bin().join("remote.git")
    }

    /// The folder `new` clones into.
    fn folder(&self) -> PathBuf {
        self.dir.path().join("demo")
    }

    /// A file of the stand-ins.
    fn write(&self, name: &str, text: &str) {
        fs::create_dir_all(self.bin()).unwrap();
        fs::write(self.bin().join(name), text).unwrap();
    }

    /// The calls of gh, one a line.
    fn log(&self) -> String {
        fs::read_to_string(self.bin().join("log")).unwrap_or_default()
    }

    /// The variables of the call: the stand-ins alone on the `PATH`, and the
    /// Git configuration of the case.
    fn variable(&self, name: &str) -> Option<String> {
        match name {
            "PATH" => Some(self.bin().display().to_string()),
            "GIT_CONFIG_GLOBAL" => Some(self.dir.path().join("gitconfig").display().to_string()),
            "GIT_CONFIG_NOSYSTEM" => Some("1".to_owned()),
            _ => None,
        }
    }

    /// `new` on `example/demo` (or `address`), public unless said otherwise,
    /// with these answers: how it ended and its report.
    fn run(&self, address: &str, visibility: Visibility, answers: Answers) -> (Ended, String) {
        self.run_with(address, visibility, answers, None)
    }

    fn run_with(
        &self,
        address: &str,
        visibility: Visibility,
        answers: Answers,
        input: Option<&str>,
    ) -> (Ended, String) {
        let central = central();
        let variables = |name: &str| self.variable(name);
        let call = Call {
            address: new::address(address).unwrap(),
            visibility,
            answers,
            folder: self.folder(),
            central: &central,
            version: VERSION,
            variables: &variables,
            register: BUILTIN_REGISTER,
            defaults: BUILTIN_DEFAULTS,
        };
        let mut out = Vec::new();
        let ended = match input {
            Some(text) => new::run(&call, Some(&mut text.as_bytes()), &mut out),
            None => new::run(&call, None, &mut out),
        };
        (ended, String::from_utf8(out).unwrap())
    }

    /// A Git call in the repository on "GitHub".
    fn remote_git(&self, args: &[&str]) -> String {
        let output = Command::new(real_git())
            .arg("--git-dir")
            .arg(self.remote())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8(output.stdout).unwrap()
    }
}

/// The answers of the call: only a purpose.
fn with_purpose() -> Answers {
    Answers {
        purpose: answers::purpose(PURPOSE).unwrap(),
        ..Answers::default()
    }
}

#[test]
fn a_new_repository_gets_its_settings_and_its_pull_request() {
    let scene = Scene::new();
    fs::create_dir(scene.folder()).unwrap();

    let (ended, report) = scene.run("example/demo", Visibility::Public, with_purpose());

    assert_eq!(ended, Ended::Opened, "{report}");
    // init's next steps and the owner's block are this report's to give.
    assert!(!report.contains("Next steps:"), "{report}");
    assert!(
        !report.contains("on the day the repository switches:"),
        "{report}"
    );
    for line in [
        "licence: eupl-1.2, as --visibility public gives it; --license changes it, and --license \
         open leaves the marker\n",
        "owner: @someone, the account signed in to gh; --owner changes it, and --owner \"\" \
         leaves the marker\n",
        "Created https://github.com/example/demo, public.\n",
        "Merge settings, as read back: allow_squash_merge true, squash_merge_commit_title \
         \"PR_TITLE\", squash_merge_commit_message \"PR_BODY\", allow_merge_commit true, \
         merge_commit_title \"PR_TITLE\", merge_commit_message \"PR_BODY\", \
         delete_branch_on_merge true.\n",
        "Created the branch ci/central-pipeline.\n",
        "Phase 0 passes on the files init wrote.\n",
        "Opened the pull request https://github.com/example/demo/pull/1.\n",
        "do not apply: the repository carries the property pipeline = central from its creation",
    ] {
        assert!(report.contains(line), "{line:?} in:\n{report}");
    }
    let log = scene.log();
    assert!(
        log.contains(
            "gh api -X POST orgs/example/repos -f name=demo -f visibility=public\n\
             gh api -X PATCH repos/example/demo -F allow_squash_merge=true \
             -f squash_merge_commit_title=PR_TITLE -f squash_merge_commit_message=PR_BODY \
             -F allow_merge_commit=true -f merge_commit_title=PR_TITLE \
             -f merge_commit_message=PR_BODY -F delete_branch_on_merge=true\n\
             gh api repos/example/demo\n\
             gh api -X POST repos/example/demo/pulls -f title=ci: add the central pipeline \
             -f head=ci/central-pipeline -f base=main -f body=Adds the central pipeline"
        ),
        "{log}"
    );

    // main holds the first commit alone, with no file; the branch the
    // pull request comes from holds what init wrote, on top of it.
    assert_eq!(
        scene.remote_git(&["log", "--format=%s", "main"]),
        "chore: create the repository\n"
    );
    assert_eq!(scene.remote_git(&["ls-tree", "-r", "main"]), "");
    assert_eq!(
        scene.remote_git(&["log", "--format=%s", "ci/central-pipeline"]),
        "ci: add the central pipeline\nchore: create the repository\n"
    );
    let files = scene.remote_git(&["ls-tree", "-r", "--name-only", "ci/central-pipeline"]);
    for file in [".nebensound/repo.toml", "LICENSE", ".github/CODEOWNERS"] {
        assert!(files.contains(file), "{file} in {files}");
    }
    let owners = scene.remote_git(&["show", "ci/central-pipeline:.github/CODEOWNERS"]);
    assert!(owners.contains("\n* @someone\n"), "{owners}");
    let licence = scene.remote_git(&["show", "ci/central-pipeline:LICENSE"]);
    assert_eq!(licence, Licence::Eupl.text());
}

#[test]
fn a_pull_request_github_took_is_open_also_without_its_address() {
    let scene = Scene::new();
    scene.write("answer-pulls", "{}");

    let (ended, report) = scene.run("example/demo", Visibility::Public, with_purpose());

    assert_eq!(ended, Ended::Opened, "{report}");
    assert!(
        report.contains(
            "Opened the pull request from ci/central-pipeline; GitHub answered without \
             html_url, so its address is on the page of the repository.\n"
        ),
        "{report}"
    );
    assert!(!report.contains("Stopped at"), "{report}");
}

#[test]
fn a_repository_of_an_organization_left_with_a_marker_is_told_the_switch_day_does_not_apply() {
    let scene = Scene::new();

    let (ended, report) = scene.run("example/demo", Visibility::Private, with_purpose());

    assert_eq!(ended, Ended::Stopped, "{report}");
    assert!(!report.contains("Next steps:"), "{report}");
    assert!(
        !report.contains("on the day the repository switches:"),
        "{report}"
    );
    // What is left: the markers, then the commit, the push and the pull
    // request.
    assert!(
        report.contains(
            "Left to do:\n- take the decisions the markers name, add the files, and run \
             `nebensound-repo check --visibility private` until it passes\n- commit the files \
             as \"ci: add the central pipeline\"\n- push the branch ci/central-pipeline\n- open \
             its pull request against main, titled \"ci: add the central pipeline\"\nThe steps \
             of the day a repository switches ("
        ),
        "{report}"
    );
    assert!(
        report.ends_with(
            "do not apply: the repository carries the property pipeline = central from its \
             creation and has no ruleset of its own.\nNothing was deleted.\n"
        ),
        "{report}"
    );
}

#[test]
fn a_folder_that_holds_a_licence_is_refused_as_a_folder() {
    let scene = Scene::new();
    fs::create_dir(scene.folder()).unwrap();
    fs::write(scene.folder().join("LICENSE"), "MIT\n").unwrap();

    let (ended, report) = scene.run("example/demo", Visibility::Public, with_purpose());

    assert_eq!(ended, Ended::Stopped, "{report}");
    assert!(
        report.starts_with(&format!(
            "{} exists and is not empty, and new clones into it\n",
            scene.folder().display()
        )),
        "{report}"
    );
    assert!(!report.contains("--license answers"), "{report}");
}

#[test]
fn a_personal_repository_is_not_said_to_carry_a_property() {
    let scene = Scene::new();

    let (ended, report) = scene.run("someone/demo", Visibility::Public, with_purpose());

    assert_eq!(ended, Ended::Opened, "{report}");
    assert!(
        report.ends_with("Opened the pull request https://github.com/example/demo/pull/1.\n"),
        "{report}"
    );
    assert!(!report.contains("pipeline = central"), "{report}");
}

#[test]
fn a_marker_left_stops_before_the_pull_request() {
    let scene = Scene::new();
    // The account signed in owns it: a personal repository, private, whose
    // audience is left open.
    let (ended, report) = scene.run("someone/demo", Visibility::Private, with_purpose());

    assert_eq!(ended, Ended::Stopped, "{report}");
    assert!(
        report.contains("licence: proprietary, as --visibility private gives it"),
        "{report}"
    );
    // init's report names the marker, with its file, line and column.
    assert!(
        report.contains(
            "  .nebensound/repo.toml:10:3: write audience = \"internal\" or \"customer\".\n"
        ),
        "{report}"
    );
    assert!(
        report.contains(
            "Stopped at: take the decisions the markers name, add the files, and run \
             `nebensound-repo check --visibility private` until it passes. init left 1 \
             marker(s), each named in its report, and a pull request opens only without one\n\
             On GitHub: the repository https://github.com/example/demo, its first commit, \
             \"chore: create the repository\", on main, the merge settings, as read back: \
             allow_squash_merge true,"
        ),
        "{report}"
    );
    assert!(
        report.contains(&format!(
            "On this computer: the clone in {}, on the branch ci/central-pipeline, with the \
             files init wrote.\nLeft to do:\n- take the decisions",
            scene.folder().display()
        )),
        "{report}"
    );
    assert!(report.ends_with("Nothing was deleted.\n"), "{report}");
    let log = scene.log();
    assert!(
        log.contains("gh api -X POST user/repos -f name=demo -F private=true\n"),
        "{log}"
    );
    assert!(!log.contains("/pulls"), "{log}");
    assert_eq!(
        scene.remote_git(&["branch", "--format=%(refname:short)"]),
        "main\n"
    );
}

#[test]
fn answers_that_contradict_are_refused_before_anything_is_asked() {
    let scene = Scene::new();
    let answers = Answers {
        audience: Answer::Is(nebensound_repo::model::Audience::Internal),
        ..Answers::default()
    };

    let (ended, report) = scene.run("example/demo", Visibility::Public, answers);

    assert_eq!(ended, Ended::Refused);
    assert!(
        report.starts_with("the audience internal does not fit a repository that is public"),
        "{report}"
    );
    assert_eq!(scene.log(), "");
}

/// A check before the first change: the address, the visibility, the files
/// the stand-in of gh answers from, and what the report must say.
type Check = (
    &'static str,
    Visibility,
    &'static [(&'static str, &'static str)],
    &'static str,
);

const CHECKS: &[Check] = &[
    (
        "example/demo",
        Visibility::Public,
        &[(
            "fail-user",
            "To get started with GitHub CLI, please run:  gh auth login",
        )],
        "gh is not signed in, or cannot reach GitHub: To get started with GitHub CLI",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("answer-user", "HTTP/2.0 200 OK\r\n\r\nno JSON")],
        "GitHub answered no JSON: ",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("answer-user", "{}")],
        "GitHub answered without login",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[(
            "answer-user",
            "HTTP/2.0 200 OK\r\nX-Oauth-Scopes: repo\r\n\r\n{\"login\":\"someone\"}",
        )],
        "the sign-in of gh lacks the scope workflow; `gh auth refresh --scopes workflow` \
         adds it",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[(
            "answer-user",
            "HTTP/2.0 200 OK\r\nX-Oauth-Scopes: \r\n\r\n{\"login\":\"someone\"}",
        )],
        "the sign-in of gh lacks the scope repo and the scope workflow; `gh auth refresh \
         --scopes repo,workflow` adds it",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("answer-user", "{\"login\":\"-x\\u001b[2J\"}")],
        "GitHub answered -x\\u{1b}[2J as the login of gh's sign-in, which names no account",
    ),
    (
        "someone/demo",
        Visibility::Internal,
        &[],
        "someone is a personal account, which holds no internal repository",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("fail-membership", "gh: Not Found (HTTP 404)")],
        "GitHub shows no membership of someone in example (HTTP 404): example is neither the \
         account signed in to gh nor an organization it is a member of, or the sign-in of gh \
         may not read memberships (a classic token needs the scope read:org)",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("fail-membership", "gh: Server Error (HTTP 502)")],
        "GitHub did not say whether someone is a member of example: gh: Server Error",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("answer-membership", "{}")],
        "GitHub answered without state",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("answer-membership", "{\"state\":\"active\"}")],
        "GitHub answered without role",
    ),
    (
        "example/demo",
        Visibility::Private,
        &[
            (
                "answer-membership",
                "{\"state\":\"active\",\"role\":\"member\"}",
            ),
            ("fail-organization", "gh: Forbidden (HTTP 403)"),
        ],
        "GitHub did not describe the organization example: gh: Forbidden (HTTP 403)",
    ),
    (
        "example/demo",
        Visibility::Private,
        &[
            (
                "answer-membership",
                "{\"state\":\"active\",\"role\":\"member\"}",
            ),
            ("answer-organization", "no JSON"),
        ],
        "GitHub answered no JSON: ",
    ),
    (
        "example/demo",
        Visibility::Private,
        &[
            (
                "answer-membership",
                "{\"state\":\"pending\",\"role\":\"admin\"}",
            ),
            (
                "answer-organization",
                "{\"members_can_create_private_repositories\":false}",
            ),
        ],
        "someone does not administer example, and the organization does not let its \
         members create private repositories (members_can_create_private_repositories)",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("created", "")],
        "example/demo exists already",
    ),
    (
        "example/demo",
        Visibility::Public,
        &[("fail-absent", "gh: Server Error (HTTP 500)")],
        "GitHub did not say whether example/demo exists: gh: Server Error (HTTP 500)",
    ),
];

#[test]
fn every_check_stops_before_the_first_change() {
    for (address, visibility, files, said) in CHECKS {
        let scene = Scene::new();
        for (name, text) in *files {
            scene.write(name, text);
        }

        let (ended, report) = scene.run(address, *visibility, with_purpose());

        assert_eq!(ended, Ended::Stopped, "{said}: {report}");
        assert!(report.contains(said), "{said:?} in:\n{report}");
        assert!(
            report.ends_with("\nNothing was created or changed, on GitHub or on this computer.\n"),
            "{report}"
        );
        assert!(!scene.log().contains(" -X "), "{}", scene.log());
        assert!(!scene.folder().exists());
    }
}

#[test]
fn the_programs_and_the_person_are_checked_first() {
    // Without Git.
    let scene = Scene::new();
    fs::remove_file(scene.bin().join("git")).unwrap();
    let (ended, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert_eq!(ended, Ended::Stopped);
    assert!(
        report.starts_with("Git is not on the PATH, and new commits with it\n"),
        "{report}"
    );

    // Without gh.
    let scene = Scene::new();
    fs::remove_file(scene.bin().join("gh")).unwrap();
    let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert!(
        report.starts_with("gh, the GitHub CLI, is not on the PATH"),
        "{report}"
    );

    // gh that cannot be started.
    let scene = Scene::new();
    executable(&scene.bin().join("gh"), "#!/nowhere/sh\n");
    let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert!(
        report.starts_with("gh is not signed in, or cannot reach GitHub: "),
        "{report}"
    );

    // Git that knows nobody to commit as.
    let scene = Scene::new();
    fs::write(scene.dir.path().join("gitconfig"), "").unwrap();
    let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert!(
        report.starts_with(
            "Git knows no user.name to commit with; set it with `git config --global user.name`\n"
        ),
        "{report}"
    );

    // A folder that is not empty, and one that cannot be read.
    let scene = Scene::new();
    fs::create_dir(scene.folder()).unwrap();
    fs::write(scene.folder().join("notes.md"), "x\n").unwrap();
    let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert!(
        report.starts_with(&format!(
            "{} exists and is not empty, and new clones into it\n",
            scene.folder().display()
        )),
        "{report}"
    );
    let scene = Scene::new();
    fs::write(scene.folder(), "a file\n").unwrap();
    let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert!(
        report.starts_with(&format!(
            "{} cannot be read, and new clones into it: ",
            scene.folder().display()
        )),
        "{report}"
    );
}

#[test]
fn git_reaches_github_with_gh_as_its_only_credential_helper() {
    let scene = Scene::new();
    let config = fs::read_to_string(scene.dir.path().join("gitconfig")).unwrap();

    let (ended, report) = scene.run("example/demo", Visibility::Public, with_purpose());

    assert_eq!(ended, Ended::Opened, "{report}");
    let log = fs::read_to_string(scene.bin().join("git-log")).unwrap();
    let helper = format!(
        "-c credential.helper= -c credential.helper=!'{}' auth git-credential",
        scene.bin().join("gh").display()
    );
    let online: Vec<&str> = log
        .lines()
        .filter(|line| line.contains(" clone ") || line.contains(" push "))
        .collect();
    assert_eq!(online.len(), 3, "{log}");
    for line in &online {
        assert!(line.contains(&helper), "{line}");
    }
    // Only the calls that reach GitHub get it, and Git asks nothing on a
    // terminal in any call.
    assert_eq!(log.matches("credential.helper").count(), 6, "{log}");
    assert!(
        log.lines().all(|line| line.ends_with("(prompt 0)")),
        "{log}"
    );
    // No configuration is changed: neither the person's nor the clone's.
    assert_eq!(
        fs::read_to_string(scene.dir.path().join("gitconfig")).unwrap(),
        config
    );
    let clone = fs::read_to_string(scene.folder().join(".git/config")).unwrap();
    assert!(!clone.contains("credential"), "{clone}");
}

#[test]
fn the_checks_run_in_their_order() {
    // Every check would fail; each run names the first, and the next run
    // starts once that one is taken away.
    let scene = Scene::new();
    let gh = scene.bin().join("gh");
    fs::rename(&gh, scene.bin().join("gh-away")).unwrap();
    scene.write("fail-user", "gh: not signed in");
    let config = scene.dir.path().join("gitconfig");
    let person = fs::read_to_string(&config).unwrap();
    fs::write(&config, "").unwrap();
    scene.write("answer-user", &USER.replace("repo, workflow", "repo"));
    scene.write("fail-membership", "gh: Not Found (HTTP 404)");
    scene.write("created", "");
    fs::create_dir(scene.folder()).unwrap();
    fs::write(scene.folder().join("notes.md"), "x\n").unwrap();
    let steps: [(&str, &dyn Fn()); 7] = [
        ("gh, the GitHub CLI, is not on the PATH", &|| {
            fs::rename(scene.bin().join("gh-away"), &gh).unwrap();
        }),
        ("gh is not signed in", &|| {
            fs::remove_file(scene.bin().join("fail-user")).unwrap();
        }),
        ("Git knows no user.name to commit with", &|| {
            fs::write(&config, &person).unwrap();
        }),
        ("the sign-in of gh lacks the scope workflow", &|| {
            scene.write("answer-user", USER);
        }),
        ("GitHub shows no membership of someone in example", &|| {
            fs::remove_file(scene.bin().join("fail-membership")).unwrap();
        }),
        ("example/demo exists already", &|| {
            fs::remove_file(scene.bin().join("created")).unwrap();
        }),
        ("exists and is not empty, and new clones into it", &|| {}),
    ];
    for (said, take_away) in steps {
        let (ended, report) = scene.run("example/demo", Visibility::Public, with_purpose());
        assert_eq!(ended, Ended::Stopped, "{said}: {report}");
        assert!(report.contains(said), "{said:?} first in:\n{report}");
        assert!(!scene.log().contains(" -X "), "{}", scene.log());
        take_away();
    }
}

#[test]
fn an_organization_that_lets_its_members_create_admits_a_member() {
    let scene = Scene::new();
    scene.write(
        "answer-membership",
        "{\"state\":\"active\",\"role\":\"member\"}",
    );
    scene.write(
        "answer-organization",
        "{\"members_can_create_internal_repositories\":true}",
    );
    // A token without scopes, as a fine-grained one, is not held to them.
    scene.write(
        "answer-user",
        "HTTP/2.0 200 OK\r\n\r\n{\"login\":\"someone\"}",
    );
    scene.write("fail-create", "gh: Repository creation failed. (HTTP 422)");

    let (ended, report) = scene.run("example/demo", Visibility::Internal, with_purpose());

    assert_eq!(ended, Ended::Stopped);
    assert!(
        report.contains(
            "Stopped at: create example/demo with the visibility internal. GitHub did not \
             create it: gh: Repository creation failed. (HTTP 422)\nOn GitHub: nothing from \
             this run, since GitHub refused the creation.\nOn this computer: nothing.\nLeft to \
             do:\n\
             - create example/demo with the visibility internal\n- clone it into"
        ),
        "{report}"
    );
    assert!(
        scene
            .log()
            .contains("gh api -X POST orgs/example/repos -f name=demo -f visibility=internal\n"),
        "{}",
        scene.log()
    );
}

/// What a test prepares in the scene before it runs `new`.
type Setup<'a> = &'a dyn Fn(&Scene);

/// Runs `new` once for each case, with the setup of the case, and holds the
/// report to the step it stopped at and the reason.
fn stops_at(cases: &[(Setup<'_>, &str, &str)]) {
    for (setup, step, why) in cases {
        let scene = Scene::new();
        setup(&scene);

        let (ended, report) = scene.run("example/demo", Visibility::Public, with_purpose());

        assert_eq!(ended, Ended::Stopped, "{why}: {report}");
        assert!(report.contains(step), "{step:?} in:\n{report}");
        assert!(report.contains(why), "{why:?} in:\n{report}");
        assert!(report.ends_with("Nothing was deleted.\n"), "{report}");
        assert!(report.contains("\nOn GitHub: "), "{report}");
        // Nothing that was created is deleted.
        if scene.bin().join("created").exists() {
            assert!(scene.remote().exists(), "{}", scene.remote().display());
        }
    }
}

#[test]
fn a_step_that_fails_up_to_the_branch_says_what_stands_and_what_is_left() {
    stops_at(&[
        (
            &|scene| scene.write("answer-create", "{}"),
            "Stopped at: clone it into",
            "GitHub answered without html_url",
        ),
        (
            &|scene| scene.write("answer-create", "{\"html_url\":\"https://github.com/x\"}"),
            "Stopped at: clone it into",
            "GitHub answered without clone_url",
        ),
        (
            &|scene| scene.write("fail-git-clone-1", "fatal: the stand-in refuses"),
            "Stopped at: clone it into",
            "fatal: the stand-in refuses",
        ),
        (
            &|scene| scene.write("fail-git-commit-1", ""),
            "Stopped at: clone it into",
            "git commit --quiet --allow-empty --message chore: create the repository failed: \
             exit status: 1",
        ),
        (
            &|scene| scene.write("fail-git-push-1", "fatal: refused"),
            "Stopped at: clone it into",
            "fatal: refused",
        ),
        (
            &|scene| scene.write("fail-patch", "gh: Forbidden (HTTP 403)"),
            "Stopped at: set the merge settings",
            "GitHub did not take the merge settings: gh: Forbidden (HTTP 403)",
        ),
        (
            &|scene| scene.write("answer-repository", "no JSON"),
            "Stopped at: set the merge settings",
            "GitHub answered no JSON: ",
        ),
        (
            &|scene| scene.write("fail-repository", "gh: Server Error (HTTP 500)"),
            "Stopped at: set the merge settings",
            "GitHub did not give the settings back: gh: Server Error (HTTP 500)",
        ),
        (
            &|scene| {
                scene.write(
                    "answer-repository",
                    &settings_read_back().replace(
                        "\"merge_commit_title\":\"PR_TITLE\"",
                        "\"merge_commit_title\":\"MERGE_MESSAGE\"",
                    ),
                );
            },
            "Stopped at: set the merge settings",
            "merge_commit_title reads back as \"MERGE_MESSAGE\", not as \"PR_TITLE\"",
        ),
        (
            &|scene| scene.write("fail-git-switch-1", "fatal: no branch"),
            "Stopped at: create the branch ci/central-pipeline",
            "fatal: no branch",
        ),
    ]);
}

#[test]
fn a_step_that_fails_on_the_branch_says_what_stands_and_what_is_left() {
    stops_at(&[
        (
            &|scene| {
                scene.write(
                    "after-switch-1",
                    "printf garbage > \"$folder/.git/index\"\n",
                );
            },
            "Stopped at: run `nebensound-repo init --visibility public` there",
            "init failed: ",
        ),
        (
            &|scene| scene.write("after-switch-1", ": > \"$folder/.github\"\n"),
            "Stopped at: run `nebensound-repo init --visibility public` there",
            "init could not write every file, as its report says",
        ),
        (
            &|scene| scene.write("fail-git-add-1", "fatal: index locked"),
            "Stopped at: take the decisions the markers name",
            "fatal: index locked",
        ),
        (
            &|scene| {
                // The shell joins the two quoted halves into the marker word,
                // so that this file holds no marker of its own.
                scene.write(
                    "after-add-1",
                    "printf 'TO''DO: decide\\n' > \"$folder/notes.md\"\n\
                     \"$real\" -C \"$folder\" add notes.md\n",
                );
            },
            "Stopped at: take the decisions the markers name",
            "phase 0 found errors, each named in its report",
        ),
        (
            &|scene| scene.write("fail-git-commit-2", "fatal: hook refused"),
            "Stopped at: commit the files as \"ci: add the central pipeline\"",
            "fatal: hook refused",
        ),
        (
            &|scene| scene.write("fail-git-push-2", "fatal: refused"),
            "Stopped at: push the branch ci/central-pipeline",
            "fatal: refused",
        ),
        (
            &|scene| scene.write("fail-pulls", "gh: Validation Failed (HTTP 422)"),
            "Stopped at: open its pull request against main",
            "GitHub did not open the pull request: gh: Validation Failed (HTTP 422)",
        ),
    ]);
}

#[test]
fn what_stands_grows_with_each_step() {
    // Each case: what the scene refuses, and what the report says stands.
    let cases: [(&str, &str, &str); 4] = [
        (
            "fail-create",
            "gh: Server Error (HTTP 502)",
            "GitHub did not create it: gh: Server Error (HTTP 502)\nOn GitHub: unknown whether \
             example/demo exists; https://github.com/example/demo shows it.\nOn this \
             computer: nothing.\nLeft to do:\n- create",
        ),
        (
            "answer-create",
            "{}",
            "On GitHub: the repository example/demo.\nOn this computer: nothing.\nLeft to \
             do:\n- clone it into",
        ),
        (
            "fail-git-clone-1",
            "fatal: refused",
            "On GitHub: the repository https://github.com/example/demo.\nOn this computer: \
             nothing.\n",
        ),
        (
            "fail-git-push-1",
            "fatal: refused",
            "On GitHub: the repository https://github.com/example/demo.\nOn this computer: \
             the clone in ",
        ),
    ];
    for (name, text, stands) in cases {
        let scene = Scene::new();
        scene.write(name, text);
        let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
        assert!(report.contains(stands), "{stands:?} in:\n{report}");
    }

    // Stopped at the push of the branch: everything but the branch on
    // GitHub stands.
    let scene = Scene::new();
    scene.write("fail-git-push-2", "fatal: refused");
    let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert!(
        report.contains(&format!(
            "On this computer: the clone in {}, on the branch ci/central-pipeline, with the \
             files init wrote, committed as \"ci: add the central pipeline\".\nLeft to do:\n\
             - push the branch ci/central-pipeline\n- open its pull request",
            scene.folder().display()
        )),
        "{report}"
    );

    // Stopped at the pull request: the branch stands on GitHub too.
    let scene = Scene::new();
    scene.write("fail-pulls", "gh: Validation Failed (HTTP 422)");
    let (_, report) = scene.run("example/demo", Visibility::Public, with_purpose());
    assert!(
        report.contains("delete_branch_on_merge true, the branch ci/central-pipeline.\n"),
        "{report}"
    );
}

#[test]
fn a_terminal_is_asked_what_no_argument_answers_before_anything_is_created() {
    let scene = Scene::new();
    scene.write("fail-create", "gh: stop here");

    let (ended, report) = scene.run_with(
        "example/demo",
        Visibility::Private,
        Answers::default(),
        Some("customer\nReads the sensors.\n"),
    );

    assert_eq!(ended, Ended::Stopped);
    // The audience and the purpose are asked; the licence and the owner are
    // answered already.
    assert_eq!(report.matches("? (").count(), 2, "{report}");
    assert!(!report.contains("Who owns"), "{report}");
    assert!(!report.contains("Which licence"), "{report}");
    let asked = report.find("For whom").unwrap();
    assert!(report.find("owner: @someone").unwrap() < asked, "{report}");
    assert!(
        asked < report.find("Stopped at: create").unwrap(),
        "{report}"
    );
}

#[test]
fn an_argument_replaces_a_default() {
    let scene = Scene::new();
    scene.write("fail-create", "gh: stop here");
    let answers = Answers {
        licence: Answer::Open,
        owners: answers::owners("@example/maintainers").unwrap(),
        ..with_purpose()
    };

    let (_, report) = scene.run("example/demo", Visibility::Public, answers);

    assert!(!report.contains("licence: "), "{report}");
    assert!(!report.contains("owner: "), "{report}");
}

#[test]
fn the_merge_settings_are_those_the_document_sets() {
    let document = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/repository-settings.md"),
    )
    .unwrap();
    let call = document
        .split("gh api -X PATCH repos/Nebensound/<repository> \\\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("the document sets the settings with one call");
    let documented: Vec<String> = call
        .split('\\')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    let held: Vec<String> = MERGE_SETTINGS
        .iter()
        .map(|(name, setting)| match setting {
            new::Setting::Flag(flag) => format!("-F {name}={flag}"),
            new::Setting::Text(text) => format!("-f {name}={text}"),
        })
        .collect();
    assert_eq!(documented, held);

    // The read-back of the document expects the same values, in the same
    // order, and the tool compares what it reads back with them.
    let expected = document
        .split("# expected on every line, after the name:\n#")
        .nth(1)
        .and_then(|rest| rest.lines().next())
        .expect("the document says what the read-back expects");
    let values: Vec<String> = MERGE_SETTINGS
        .iter()
        .map(|(_, setting)| match setting {
            new::Setting::Flag(flag) => flag.to_string(),
            new::Setting::Text(text) => (*text).to_owned(),
        })
        .collect();
    assert_eq!(expected.split_whitespace().collect::<Vec<_>>(), values);
    let read: Vec<&str> = MERGE_SETTINGS.iter().map(|(name, _)| *name).collect();
    let fields = document
        .split("--jq '[.full_name, ")
        .nth(1)
        .and_then(|rest| rest.split("] | @tsv'").next())
        .expect("the document reads the settings back");
    assert_eq!(
        fields
            .split(',')
            .map(|field| field.trim().trim_start_matches('.'))
            .collect::<Vec<_>>(),
        read
    );
}

#[test]
fn an_address_names_an_account_and_a_name_that_conforms() {
    assert_eq!(
        new::address("example/demo-2"),
        Ok(Address {
            owner: "example".to_owned(),
            name: "demo-2".to_owned(),
        })
    );
    assert_eq!(
        new::address("example/demo").unwrap().to_string(),
        "example/demo"
    );
    assert_eq!(
        new::address("demo"),
        Err("\"demo\" names no repository: write <owner>/<name>".to_owned())
    );
    assert_eq!(
        new::address("-x/demo"),
        Err("\"-x\" is no account of GitHub, a user's or an organization's".to_owned())
    );
    assert_eq!(
        new::address("example/My_Tool"),
        Err(
            "nonconforming-name: the repository would be named \"My_Tool\", and a name is \
             lowercase letters and digits joined by single hyphens; my-tool would conform"
                .to_owned()
        )
    );
    assert_eq!(
        [Ended::Opened, Ended::Stopped, Ended::Refused].map(Ended::code),
        [0, 1, 2]
    );
}

#[test]
fn the_call_clones_into_a_folder_of_its_name_or_the_one_named() {
    let scene = Scene::new();
    let path = scene.bin().display().to_string();
    let config = scene.dir.path().join("gitconfig").display().to_string();
    let variables = [
        ("PATH", path.as_str()),
        ("GIT_CONFIG_GLOBAL", config.as_str()),
    ];

    // Without -C: a folder of the repository's name where the call runs,
    // here this repository's src, which is not empty.
    let (report, code) = call_with(
        &[
            "nebensound-repo",
            "new",
            "example/src",
            "--visibility",
            "public",
        ],
        &variables,
        Output::Elsewhere,
    );
    assert_eq!(code, 1, "{report}");
    assert!(
        report.starts_with("./src exists and is not empty, and new clones into it\n"),
        "{report}"
    );

    // With -C: that folder.
    let named = tempfile::tempdir().unwrap();
    fs::write(named.path().join("x"), "").unwrap();
    let root = named.path().display().to_string();
    let (report, code) = call_with(
        &[
            "nebensound-repo",
            "-C",
            &root,
            "new",
            "example/demo",
            "--visibility",
            "public",
        ],
        &variables,
        Output::Elsewhere,
    );
    assert_eq!(code, 1, "{report}");
    assert!(
        report.starts_with(&format!("{root} exists and is not empty")),
        "{report}"
    );

    // A wrong call.
    let (report, code) = call_with(
        &[
            "nebensound-repo",
            "new",
            "example/demo",
            "--visibility",
            "public",
            "--component",
            "crates/x",
        ],
        &variables,
        Output::Elsewhere,
    );
    assert_eq!(code, 2, "{report}");
    assert_eq!(
        report,
        "crates/x is none of the packages init found: it found none below the root\n"
    );

    // Central data that does not read.
    let mut out = Vec::new();
    let code = nebensound_repo::run_against(
        [
            "nebensound-repo",
            "new",
            "example/demo",
            "--visibility",
            "public",
        ],
        "not a register",
        BUILTIN_DEFAULTS,
        Output::Elsewhere,
        &mut out,
    );
    assert_eq!(code, 1);
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("the built-in register"),
        "the register"
    );
}
