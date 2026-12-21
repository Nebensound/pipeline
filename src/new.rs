//! `new`: a repository of the organization started in one call.
//!
//! It creates the repository on GitHub with a first commit that holds no
//! file, sets the merge settings every repository of the organization
//! carries and reads them back, clones it, runs `init` on the branch
//! [`BRANCH`] with the answers given, and opens the pull request that adds
//! the pipeline when no marker is left and phase 0 passes.
//!
//! It acts through the gh and the Git of the person who runs it, with their
//! rights. The tool never reads, prints or writes a token: Git gets the
//! sign-in from gh as its credential helper, on the command line of each call
//! that reaches GitHub, and the configuration of the computer is not changed.
//!
//! Everything that can be refused without the repository is refused before
//! it is created: the name, the answers, the programs, the sign-in and its
//! scopes, the right to create the repository, a repository of that name and
//! a folder that is not empty. A step that fails after the creation stops the
//! run, and the report names what stands on GitHub and on the computer and
//! what is left to do. Nothing is ever deleted.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::audience::Visibility;
use crate::central::Central;
use crate::conformance::{DEFAULT_BRANCH, conforming_name, suggested_name};
use crate::init::answers::{self, Answer, Answers, Licence};
use crate::init::{self, Reader, Survey, Terminal};
use crate::model::Audience;
use crate::report::shown;
use crate::repository::Repository;
use crate::setup::find;

/// The branch the pull request comes from.
pub const BRANCH: &str = "ci/central-pipeline";

/// The message of the first commit, which holds no file.
pub const FIRST_COMMIT: &str = "chore: create the repository";

/// The title of the pull request, and the message of its commit.
pub const TITLE: &str = "ci: add the central pipeline";

/// The scopes a sign-in of gh needs, where GitHub names its scopes: to
/// create and push to a repository, and to push workflow files.
pub const SCOPES: [&str; 2] = ["repo", "workflow"];

/// Where the merge settings are described, as the report links them.
pub const SETTINGS_DOCUMENT: &str = "https://github.com/Nebensound/pipeline/blob/main/docs/repository-settings.md#every-repository-of-the-organization";

/// Where the steps of the day a repository switches are described.
pub const SWITCH_DOCUMENT: &str = "https://github.com/Nebensound/pipeline/blob/main/docs/organization/README.md#the-day-a-repository-switches";

/// A value of a repository setting, as GitHub's API takes and gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// A boolean.
    Flag(bool),
    /// A string.
    Text(&'static str),
}

impl Setting {
    /// The value as JSON, as GitHub gives it back.
    fn json(self) -> Value {
        match self {
            Self::Flag(flag) => Value::Bool(flag),
            Self::Text(text) => Value::String(text.to_owned()),
        }
    }

    /// The field of `gh api` that sends the value: `-F` for a boolean,
    /// which gh sends as JSON, and `-f` for a string.
    fn field(self, name: &str) -> [String; 2] {
        match self {
            Self::Flag(flag) => ["-F".to_owned(), format!("{name}={flag}")],
            Self::Text(text) => ["-f".to_owned(), format!("{name}={text}")],
        }
    }
}

/// The merge settings of every repository of the organization, as
/// `docs/repository-settings.md` sets them, in its order. The one place of
/// the tool that holds them.
pub const MERGE_SETTINGS: [(&str, Setting); 7] = [
    ("allow_squash_merge", Setting::Flag(true)),
    ("squash_merge_commit_title", Setting::Text("PR_TITLE")),
    ("squash_merge_commit_message", Setting::Text("PR_BODY")),
    ("allow_merge_commit", Setting::Flag(true)),
    ("merge_commit_title", Setting::Text("PR_TITLE")),
    ("merge_commit_message", Setting::Text("PR_BODY")),
    ("delete_branch_on_merge", Setting::Flag(true)),
];

/// The variables of the environment that reach gh and Git as the call
/// gives them: where programs are found, and where Git reads its own
/// configuration. Every other variable reaches them as the process has it.
const PASSED: [&str; 3] = ["PATH", "GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM"];

/// The repository to create: `<owner>/<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// The account that owns it, a user or an organization.
    pub owner: String,
    /// Its name.
    pub name: String,
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// The repository a call names, `<owner>/<name>`.
///
/// # Errors
///
/// Returns why the text names no repository: no `/`, an owner that is no
/// account of GitHub, or a name that does not conform (`nonconforming-name`).
pub fn address(text: &str) -> Result<Address, String> {
    let Some((owner, name)) = text.split_once('/') else {
        return Err(format!(
            "\"{text}\" names no repository: write <owner>/<name>"
        ));
    };
    if !answers::account(owner) {
        return Err(format!(
            "\"{owner}\" is no account of GitHub, a user's or an organization's"
        ));
    }
    if !conforming_name(name) {
        return Err(format!(
            "nonconforming-name: the repository would be named \"{name}\", and a name is \
             lowercase letters and digits joined by single hyphens; {} would conform",
            suggested_name(name)
        ));
    }
    Ok(Address {
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

/// Everything a call of `new` runs with.
pub struct Call<'a> {
    /// The repository to create.
    pub address: Address,
    /// The visibility it is created with.
    pub visibility: Visibility,
    /// The answers given as arguments.
    pub answers: Answers,
    /// The folder it is cloned into.
    pub folder: PathBuf,
    /// The central data `init` writes from.
    pub central: &'a Central,
    /// This tool's own version, as `init` pins the caller to it.
    pub version: &'a str,
    /// The variables of the environment: where gh and Git are looked for
    /// (`PATH`), and where Git reads its configuration (`GIT_CONFIG_GLOBAL`
    /// and `GIT_CONFIG_NOSYSTEM`), each passed on to them as given.
    pub variables: &'a dyn Fn(&str) -> Option<String>,
    /// The register phase 0 runs with, as the call has it.
    pub register: &'a str,
    /// The defaults phase 0 runs with, as the call has it.
    pub defaults: &'a str,
}

/// How a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The pull request is open.
    Opened,
    /// The run stopped before it, and the report says why and what is left.
    Stopped,
    /// The call was wrong: an answer contradicts another, or the questions
    /// ended in one. Nothing was changed.
    Refused,
}

impl Ended {
    /// The exit code of the call: `0` when the pull request is open, `1`
    /// when the run stopped before it, `2` when the call was wrong.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Opened => 0,
            Self::Stopped => 1,
            Self::Refused => 2,
        }
    }
}

/// Runs `new`: checks, asks where `input` is a terminal, creates, sets up and
/// opens the pull request, and writes the report to `out` as it goes.
pub fn run(call: &Call<'_>, input: Option<&mut dyn BufRead>, out: &mut dyn Write) -> Ended {
    let mut answers = call.answers.clone();
    let mut defaults = Vec::new();
    if !answers.licence.answered() {
        let audience = if call.visibility == Visibility::Public {
            Audience::Public
        } else {
            Audience::Internal
        };
        let licence = Licence::default_for(audience);
        answers.licence = Answer::Is(licence);
        defaults.push(format!(
            "licence: {licence}, as --visibility {} gives it; --license changes it, and \
             --license open leaves the marker",
            call.visibility
        ));
    }
    let repository = Repository::at(&call.folder);
    let survey = Survey::empty(
        &repository,
        call.central,
        Some(call.visibility),
        call.address.name.clone(),
    );
    let refusals = survey.refusals(&answers, input.is_some());
    if !refusals.is_empty() {
        say(out, &refusals.join("\n"));
        return Ended::Refused;
    }

    let tools = match Tools::find(call) {
        Ok(tools) => tools,
        Err(why) => return before(out, &why),
    };
    let login = match tools.admitted(call) {
        Ok(login) => login,
        Err(why) => return before(out, &why),
    };
    if !answers.owners.answered() {
        answers.owners = answers::owners(&format!("@{login}")).unwrap_or_default();
        defaults.push(format!(
            "owner: @{login}, the account signed in to gh; --owner changes it, and --owner \"\" \
             leaves the marker"
        ));
    }
    for line in &defaults {
        say(out, line);
    }
    // The questions are asked once nothing stands in the way, before the
    // repository is created. Without a preset that fits an empty repository,
    // `--publish` was refused above, and no answer to a question can
    // contradict another; `init` checks them all again in the clone.
    let answers = match input {
        Some(input) => {
            let mut terminal = Terminal {
                input,
                output: &mut *out,
            };
            init::ask::ask(&survey, answers, &mut terminal)
        }
        None => answers,
    };

    let personal = call.address.owner.eq_ignore_ascii_case(&login);
    let mut progress = Progress {
        organization: !personal,
        ..Progress::default()
    };
    match tools.create(call, &answers, personal, &mut progress, out) {
        Ok(ended) => ended,
        Err(why) => {
            say(out, &progress.stopped(call, &why));
            Ended::Stopped
        }
    }
}

/// Says why the run stopped before it changed anything.
fn before(out: &mut dyn Write, why: &str) -> Ended {
    say(
        out,
        &format!("{why}\nNothing was created or changed, on GitHub or on this computer."),
    );
    Ended::Stopped
}

/// Writes a line of the report. What cannot be written is lost, as the
/// report of any call of the tool.
fn say(out: &mut dyn Write, line: &str) {
    let _ = writeln!(out, "{line}");
}

/// What the run has done so far, so that a step that fails can say what
/// stands and what is left.
#[derive(Debug, Default)]
struct Progress {
    /// The step under way.
    step: Step,
    /// The repository on GitHub, once created: its page, or its address
    /// while GitHub has not named the page.
    created: Option<String>,
    /// Whether the clone stands on this computer.
    cloned: bool,
    /// Whether GitHub refused the creation with a status of 4xx, so that
    /// this run created nothing.
    refused: bool,
    /// Whether the owner is an organization rather than the account signed
    /// in, so that the repository carries the organization's properties.
    organization: bool,
    /// The merge settings, as read back.
    settings: Option<String>,
}

/// The steps after the checks, in their order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    #[default]
    Create,
    FirstCommit,
    Settings,
    Branch,
    Init,
    Check,
    Commit,
    Push,
    PullRequest,
}

impl Step {
    /// Every step, in order.
    const ALL: [Self; 9] = [
        Self::Create,
        Self::FirstCommit,
        Self::Settings,
        Self::Branch,
        Self::Init,
        Self::Check,
        Self::Commit,
        Self::Push,
        Self::PullRequest,
    ];

    /// What the step does, as what is left to do names it.
    fn task(self, call: &Call<'_>) -> String {
        let folder = call.folder.display();
        let visibility = call.visibility;
        match self {
            Self::Create => format!("create {} with the visibility {visibility}", call.address),
            Self::FirstCommit => format!(
                "clone it into {folder}, and push a first commit that holds no file, \
                 \"{FIRST_COMMIT}\", to {DEFAULT_BRANCH}"
            ),
            Self::Settings => {
                format!("set the merge settings and read them back, as {SETTINGS_DOCUMENT} says")
            }
            Self::Branch => format!("create the branch {BRANCH} in {folder}"),
            Self::Init => format!(
                "run `nebensound-repo init --visibility {visibility}` there, with the answers"
            ),
            Self::Check => format!(
                "take the decisions the markers name, add the files, and run `nebensound-repo \
                 check --visibility {visibility}` until it passes"
            ),
            Self::Commit => format!("commit the files as \"{TITLE}\""),
            Self::Push => format!("push the branch {BRANCH}"),
            Self::PullRequest => {
                format!("open its pull request against {DEFAULT_BRANCH}, titled \"{TITLE}\"")
            }
        }
    }
}

impl Progress {
    /// That the steps of the day a repository switches do not apply, for a
    /// repository of an organization that was created. A personal account
    /// has no repository properties, so nothing is said for one.
    fn switch_day(&self) -> Option<String> {
        (self.organization && self.created.is_some()).then(|| {
            format!(
                "The steps of the day a repository switches ({SWITCH_DOCUMENT}) do not apply: \
                 the repository carries the property pipeline = central from its creation and \
                 has no ruleset of its own."
            )
        })
    }

    /// The report of a run that stopped at its step for this reason.
    fn stopped(&self, call: &Call<'_>, why: &str) -> String {
        let mut github = Vec::new();
        if self.refused {
            github.push("nothing from this run, since GitHub refused the creation".to_owned());
        } else if self.step == Step::Create {
            // A call that failed otherwise may still have created it, after a
            // timeout or an error of GitHub's.
            github.push(format!(
                "unknown whether {} exists; https://github.com/{} shows it",
                call.address, call.address
            ));
        }
        if let Some(created) = &self.created {
            github.push(format!("the repository {created}"));
        }
        if self.step > Step::FirstCommit {
            github.push(format!(
                "its first commit, \"{FIRST_COMMIT}\", on {DEFAULT_BRANCH}"
            ));
        }
        if let Some(settings) = &self.settings {
            github.push(format!("the merge settings, as read back: {settings}"));
        }
        if self.step > Step::Push {
            github.push(format!("the branch {BRANCH}"));
        }
        let mut computer = Vec::new();
        if self.cloned {
            computer.push(format!("the clone in {}", call.folder.display()));
        }
        if self.step > Step::Branch {
            computer.push(format!("on the branch {BRANCH}"));
        }
        if self.step > Step::Init {
            computer.push("with the files init wrote".to_owned());
        }
        if self.step > Step::Commit {
            computer.push(format!("committed as \"{TITLE}\""));
        }
        let listed = |parts: Vec<String>| {
            if parts.is_empty() {
                "nothing".to_owned()
            } else {
                parts.join(", ")
            }
        };
        let left: Vec<String> = Step::ALL
            .iter()
            .filter(|step| **step >= self.step)
            .map(|step| format!("- {}", step.task(call)))
            .collect();
        let switch_day = self
            .switch_day()
            .map_or_else(String::new, |line| format!("{line}\n"));
        format!(
            "Stopped at: {}. {why}\nOn GitHub: {}.\nOn this computer: {}.\nLeft to do:\n{}\n\
             {switch_day}Nothing was deleted.",
            self.step.task(call),
            listed(github),
            listed(computer),
            left.join("\n")
        )
    }
}

/// gh and Git, as found on the `PATH` of the call.
struct Tools<'a> {
    gh: PathBuf,
    git: PathBuf,
    variables: &'a dyn Fn(&str) -> Option<String>,
}

impl<'a> Tools<'a> {
    /// Finds gh and Git.
    fn find(call: &Call<'a>) -> Result<Self, String> {
        let path = (call.variables)("PATH").unwrap_or_default();
        let search = |command: &str| find::search(command, OsStr::new(&path), cfg!(windows));
        let git = search("git").ok_or("Git is not on the PATH, and new commits with it")?;
        let gh = search("gh").ok_or(
            "gh, the GitHub CLI, is not on the PATH, and new creates the repository with it",
        )?;
        Ok(Self {
            gh,
            git,
            variables: call.variables,
        })
    }

    /// The checks of the sign-in and the rights, in the order the issue of
    /// `new` names them: gh is signed in, Git knows whom to commit as, the
    /// sign-in has its scopes, the person may create the repository, none of
    /// that name exists, and the folder is free. The login of gh's sign-in.
    fn admitted(&self, call: &Call<'_>) -> Result<String, String> {
        let user = self
            .gh(&["api", "--include", "user"])
            .map_err(|why| format!("gh is not signed in, or cannot reach GitHub: {why}"))?;
        let (headers, body) = user.split_once("\r\n\r\n").unwrap_or(("", &user));
        let login = field(body, "login")?;
        if !answers::account(&login) {
            return Err(format!(
                "GitHub answered {} as the login of gh's sign-in, which names no account",
                shown(&login)
            ));
        }
        for key in ["user.name", "user.email"] {
            self.git(None, &["config", "--get", key]).map_err(|_| {
                format!(
                    "Git knows no {key} to commit with; set it with `git config --global {key}`"
                )
            })?;
        }
        let scopes = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("x-oauth-scopes").then(|| {
                value
                    .split(',')
                    .map(|scope| scope.trim().to_owned())
                    .collect::<Vec<String>>()
            })
        });
        if let Some(scopes) = scopes {
            let missing: Vec<&str> = SCOPES
                .into_iter()
                .filter(|scope| !scopes.iter().any(|held| held == scope))
                .collect();
            if !missing.is_empty() {
                return Err(format!(
                    "the sign-in of gh lacks the scope {}; `gh auth refresh --scopes {}` adds it",
                    missing.join(" and the scope "),
                    missing.join(",")
                ));
            }
        }
        self.may_create(call, &login)?;
        match self.gh(&["api", &format!("repos/{}", call.address)]) {
            Ok(_) => return Err(format!("{} exists already", call.address)),
            Err(why) if status(&why) == Some(404) => {}
            Err(why) => {
                return Err(format!(
                    "GitHub did not say whether {} exists: {why}",
                    call.address
                ));
            }
        }
        match fs::read_dir(&call.folder).map(|mut entries| entries.next().is_none()) {
            Ok(true) => {}
            Ok(false) => {
                return Err(format!(
                    "{} exists and is not empty, and new clones into it",
                    call.folder.display()
                ));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "{} cannot be read, and new clones into it: {error}",
                    call.folder.display()
                ));
            }
        }
        Ok(login)
    }

    /// Whether the person signed in may create a repository of the call's
    /// visibility in its owner: it is their own account, they administer the
    /// organization, or the organization lets its members do it.
    fn may_create(&self, call: &Call<'_>, login: &str) -> Result<(), String> {
        let owner = &call.address.owner;
        let visibility = call.visibility;
        if owner.eq_ignore_ascii_case(login) {
            return if visibility == Visibility::Internal {
                Err(format!(
                    "{owner} is a personal account, which holds no internal repository"
                ))
            } else {
                Ok(())
            };
        }
        let membership = self
            .gh(&["api", &format!("user/memberships/orgs/{owner}")])
            .map_err(|why| {
                if status(&why) == Some(404) {
                    format!(
                        "GitHub shows no membership of {login} in {owner} (HTTP 404): {owner} is \
                         neither the account signed in to gh nor an organization it is a member \
                         of, or the sign-in of gh may not read memberships (a classic token \
                         needs the scope read:org)"
                    )
                } else {
                    format!("GitHub did not say whether {login} is a member of {owner}: {why}")
                }
            })?;
        if field(&membership, "state")? == "active" && field(&membership, "role")? == "admin" {
            return Ok(());
        }
        let organization = self
            .gh(&["api", &format!("orgs/{owner}")])
            .map_err(|why| format!("GitHub did not describe the organization {owner}: {why}"))?;
        let key = format!("members_can_create_{visibility}_repositories");
        if value(&organization)?.get(&key) == Some(&Value::Bool(true)) {
            Ok(())
        } else {
            Err(format!(
                "{login} does not administer {owner}, and the organization does not let its \
                 members create {visibility} repositories ({key})"
            ))
        }
    }

    /// The steps after the checks: creates the repository and everything
    /// after it, with each step recorded in `progress` before it starts.
    fn create(
        &self,
        call: &Call<'_>,
        answers: &Answers,
        personal: bool,
        progress: &mut Progress,
        out: &mut dyn Write,
    ) -> Result<Ended, String> {
        let owner = &call.address.owner;
        let name = &call.address.name;
        let visibility = call.visibility;
        let created = if personal {
            self.gh(&[
                "api",
                "-X",
                "POST",
                "user/repos",
                "-f",
                &format!("name={name}"),
                "-F",
                &format!("private={}", visibility != Visibility::Public),
            ])
        } else {
            self.gh(&[
                "api",
                "-X",
                "POST",
                &format!("orgs/{owner}/repos"),
                "-f",
                &format!("name={name}"),
                "-f",
                &format!("visibility={visibility}"),
            ])
        }
        .map_err(|why| {
            progress.refused = status(&why).is_some_and(|code| (400..500).contains(&code));
            format!("GitHub did not create it: {why}")
        })?;
        // It exists from here on, whatever the answer holds.
        progress.created = Some(call.address.to_string());
        progress.step = Step::FirstCommit;
        let page = field(&created, "html_url")?;
        let clone = field(&created, "clone_url")?;
        say(out, &format!("Created {}, {visibility}.", shown(&page)));
        progress.created = Some(shown(&page));
        self.first_commit(call, &clone, progress, out)?;

        progress.step = Step::Settings;
        let settings = self.settings(call)?;
        say(out, &format!("Merge settings, as read back: {settings}."));
        progress.settings = Some(settings);

        progress.step = Step::Branch;
        self.each(&call.folder, &[&["switch", "--quiet", "--create", BRANCH]])?;
        say(out, &format!("Created the branch {BRANCH}."));
        self.adopt(call, answers, progress, out)
    }

    /// Clones the new repository and pushes a first commit that holds no
    /// file to its default branch.
    fn first_commit(
        &self,
        call: &Call<'_>,
        clone: &str,
        progress: &mut Progress,
        out: &mut dyn Write,
    ) -> Result<(), String> {
        let folder = call.folder.as_path();
        self.online(
            None,
            &[OsStr::new("clone"), OsStr::new(clone), folder.as_os_str()],
        )?;
        progress.cloned = true;
        self.each(
            folder,
            &[
                &[
                    "symbolic-ref",
                    "HEAD",
                    &format!("refs/heads/{DEFAULT_BRANCH}"),
                ],
                &[
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "--message",
                    FIRST_COMMIT,
                ],
            ],
        )?;
        self.online(
            Some(folder),
            &[
                OsStr::new("push"),
                OsStr::new("origin"),
                OsStr::new(DEFAULT_BRANCH),
            ],
        )?;
        say(
            out,
            &format!(
                "Pushed \"{FIRST_COMMIT}\" to {DEFAULT_BRANCH}, from the clone in {}.",
                folder.display()
            ),
        );
        Ok(())
    }

    /// The steps on the branch: runs `init`, checks what it wrote, commits,
    /// pushes and opens the pull request.
    fn adopt(
        &self,
        call: &Call<'_>,
        answers: &Answers,
        progress: &mut Progress,
        out: &mut dyn Write,
    ) -> Result<Ended, String> {
        let folder = call.folder.as_path();
        let visibility = call.visibility;
        progress.step = Step::Init;
        let repository = Repository::at(folder);
        // The answers were held against `Survey::empty`, which is what the
        // clone holds; `init` reads it and writes, and leaves the next steps
        // to this report.
        let outcome = Survey::read(&repository, call.central, Some(visibility))
            .map_err(|failure| format!("init failed: {failure}"))?
            .write(answers, call.version, Reader::New);
        say(out, outcome.report.trim_end());
        if outcome.failed {
            return Err("init could not write every file, as its report says".to_owned());
        }

        progress.step = Step::Check;
        if outcome.markers > 0 {
            return Err(format!(
                "init left {} marker(s), each named in its report, and a pull request opens only \
                 without one",
                outcome.markers
            ));
        }
        self.each(folder, &[&["add", "--all"]])?;
        let (report, passed) = crate::phase_zero(
            folder,
            visibility,
            call.register,
            call.defaults,
            call.variables,
        );
        if !passed {
            say(out, report.trim_end());
            return Err("phase 0 found errors, each named in its report".to_owned());
        }
        say(out, "Phase 0 passes on the files init wrote.");

        progress.step = Step::Commit;
        self.each(folder, &[&["commit", "--quiet", "--message", TITLE]])?;

        progress.step = Step::Push;
        self.online(
            Some(folder),
            &[
                OsStr::new("push"),
                OsStr::new("--set-upstream"),
                OsStr::new("origin"),
                OsStr::new(BRANCH),
            ],
        )?;

        progress.step = Step::PullRequest;
        let body = format!(
            "Adds the central pipeline: the files `nebensound-repo init` wrote for this new \
             repository, with no marker left, on which phase 0 passes.\n\nOpened by \
             `nebensound-repo new`, version {}.",
            call.version
        );
        let pull = self
            .gh(&[
                "api",
                "-X",
                "POST",
                &format!("repos/{}/pulls", call.address),
                "-f",
                &format!("title={TITLE}"),
                "-f",
                &format!("head={BRANCH}"),
                "-f",
                &format!("base={DEFAULT_BRANCH}"),
                "-f",
                &format!("body={body}"),
            ])
            .map_err(|why| format!("GitHub did not open the pull request: {why}"))?;
        // Once GitHub took the call, the pull request is open, whatever its
        // answer holds.
        match field(&pull, "html_url") {
            Ok(page) => say(out, &format!("Opened the pull request {}.", shown(&page))),
            Err(why) => say(
                out,
                &format!(
                    "Opened the pull request from {BRANCH}; {why}, so its address is on the \
                     page of the repository."
                ),
            ),
        }
        if let Some(line) = progress.switch_day() {
            say(out, &line);
        }
        Ok(Ended::Opened)
    }

    /// Sets the merge settings and reads them back: each as GitHub gives it,
    /// or why one reads back otherwise.
    fn settings(&self, call: &Call<'_>) -> Result<String, String> {
        let path = format!("repos/{}", call.address);
        let mut args: Vec<String> = ["api", "-X", "PATCH", &path].map(str::to_owned).into();
        for (name, setting) in MERGE_SETTINGS {
            args.extend(setting.field(name));
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.gh(&args)
            .map_err(|why| format!("GitHub did not take the merge settings: {why}"))?;
        let read = value(
            &self
                .gh(&["api", &path])
                .map_err(|why| format!("GitHub did not give the settings back: {why}"))?,
        )?;
        let mut shown = Vec::new();
        for (name, setting) in MERGE_SETTINGS {
            let found = read.get(name).cloned().unwrap_or(Value::Null);
            if found != setting.json() {
                return Err(format!(
                    "{name} reads back as {found}, not as {}",
                    setting.json()
                ));
            }
            shown.push(format!("{name} {found}"));
        }
        Ok(shown.join(", "))
    }

    /// One call of gh: what it printed, or why it failed.
    fn gh(&self, args: &[&str]) -> Result<String, String> {
        let mut command = self.command(&self.gh);
        command.args(args);
        output(command)
    }

    /// One call of Git, in `folder` where there is one.
    fn git(&self, folder: Option<&Path>, args: &[&str]) -> Result<String, String> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        self.git_os(folder, &[], &args)
    }

    /// Calls of Git in `folder`, one after the other, until one fails.
    fn each(&self, folder: &Path, calls: &[&[&str]]) -> Result<(), String> {
        for args in calls {
            self.git(Some(folder), args)?;
        }
        Ok(())
    }

    /// One call of Git that reaches GitHub: with gh as its only credential
    /// helper, for this call alone.
    fn online(&self, folder: Option<&Path>, args: &[&OsStr]) -> Result<String, String> {
        let helper = format!(
            "credential.helper=!'{}' auth git-credential",
            self.gh.display().to_string().replace('\'', r"'\''")
        );
        let config = [
            OsStr::new("-c"),
            OsStr::new("credential.helper="),
            OsStr::new("-c"),
            OsStr::new(&helper),
        ];
        self.git_os(folder, &config, args)
    }

    fn git_os(
        &self,
        folder: Option<&Path>,
        config: &[&OsStr],
        args: &[&OsStr],
    ) -> Result<String, String> {
        let mut command = self.command(&self.git);
        if let Some(folder) = folder {
            command.arg("-C").arg(folder);
        }
        command.args(config).args(args);
        output(command).map_err(|why| {
            let shown: Vec<String> = args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            format!("git {} failed: {why}", shown.join(" "))
        })
    }

    /// A command of `program`, with the variables of the call and no
    /// question to a terminal.
    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        for name in PASSED {
            match (self.variables)(name) {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null());
        command
    }
}

/// What a program printed, or why it failed: what it wrote on standard
/// error, or how it ended where it wrote nothing.
fn output(mut command: Command) -> Result<String, String> {
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    // What a program says can come from GitHub; each line is shown as text.
    let said: Vec<String> = String::from_utf8_lossy(&output.stderr)
        .trim()
        .lines()
        .map(shown)
        .collect();
    let said = said.join("\n");
    Err(if said.is_empty() {
        output.status.to_string()
    } else {
        said
    })
}

/// The status of GitHub's answer that gh names when a call fails, as in
/// `gh: Not Found (HTTP 404)`; [`None`] where it names none, as after a
/// timeout.
fn status(said: &str) -> Option<u16> {
    said.rsplit_once("(HTTP ")
        .and_then(|(_, rest)| rest.split(')').next())
        .and_then(|code| code.parse().ok())
}

/// The JSON GitHub answered.
fn value(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|error| format!("GitHub answered no JSON: {error}"))
}

/// A string field of the JSON GitHub answered.
fn field(text: &str, key: &str) -> Result<String, String> {
    value(text)?
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("GitHub answered without {key}"))
}
