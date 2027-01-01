# nebensound-repo

The tool for the tasks of a repository: it reads a `.nebensound/repo.toml`,
resolves it and checks it against what the repository holds — **phase 0**. The
same binary in development and in CI: two ways would be two answers to one
question.

## Layout

```text
Cargo.toml      the tool, the package at the root of the repository, and the workspace
src/, tests/    its code and its tests
register.toml   the register, compiled in
defaults.toml   what every repository declares without writing it down
rules/          the pipeline's defaults for the linters
run/, schemas/  what `run` hands the programs, compiled in
xtask/          the xtask of this repository, the workspace's other member
```

The package lies at the root, so that the repository unit is the tool: the
version writer `cargo` writes the repository's version into the root
`Cargo.toml`, and the program built from it carries the version of the
pipeline. The workspace has one lockfile, and the tool is its one default
member, so a Cargo command at the root without `--package` or `--workspace`
builds the tool alone. The test cases below `cases` are Cargo projects of their
own and stay out of the workspace: the root manifest excludes that folder.

The tool is one package, a library and the program: one name, one version. The
part of the library that understands the format deliberately has no input and
no output; it is handed a declaration, the vocabulary and a list of paths, and
answers with a tree. Everything that finds that tree and shows it lives beside
it in the same package.

What only the program needs is the feature `program`, which is on by default
and which the binary requires: the downloading and unpacking of `setup`, the
programs `run` starts, and the JSON Schema of `schema`. Building and installing
the tool take no flag. What builds on the library alone switches the default
features off and compiles none of it.

`rules/` holds the defaults that the CSS and Markdown checks and
the Python check lay a repository's own linter configuration over. The tool
compiles the ones of Stylelint and Markdownlint in,
both to hand them to the linters in `run` and to show how a repository's rules
stand to them ([The rules](#the-rules)), so both speak of the same files, and a
change to one of them is a change to the tool, which builds it again. The
default of Ruff is compiled in the same way, for the Python check of `run` and
to show it. What else `run` hands the programs
is compiled in as well: `schemas/`, the JSON Schemas the TOML check assigns and
the one the YAML check holds the Dependabot configuration against
([their README](../schemas/README.md)). The page rules of the HTML check are
code of the tool ([`src/run/html/page.rs`](../src/run/html/page.rs)), which
reads them off the document html5ever parses.

The tool is published to no registry. Each release of this repository carries
its binary for the targets of the build `cargo-release` as assets, built from
the commit of the release and printing its version, so it is the same tool in
the same version, not a second one that can fall behind. Every job of a
caller's run fetches the binary of the release on the commit it pins and
verifies it (`.github/actions/tool`); where that commit carries no release, the
action builds the tool from the source of that commit, which prints `0.0.0`.

## Calls

```text
nebensound-repo [-C <directory>] [check [--name <name>] [--default-branch <branch>] [--visibility <public|private|internal>] | init [--visibility <public|private|internal>] | new <owner>/<name> --visibility <public|private|internal> | tree | explain <path> | dependabot | plan [--pull-request <number> --message <message>] | version [--markdown] [--pull-request <number> --message <message>] | files [-z] <check> <unit> | run [--plan <file>] <check> <unit> | build [--plan <file>] <build> <unit> | excluded-packages | write-versions [--plan <file>] [--workspace <path>] | setup [--pinned] [--with-runtimes] [--check] [<check or build> ...] | declare | job <entry> | gather --declare <result> --checks <result> --builds <result> --planned <json> | xtask | release | schema | register | ui]
```

| Call                | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `check`             | Runs phase 0 and prints all of it: the resolved configuration, the linter rules laid over the defaults, the tree, the findings (annotations in a workflow run) and the counts. Warns where the name or default branch (`--name`, `--default-branch`, else Git) or a minimum file departs from the conventions. With `--visibility`, how GitHub shows the repository, it holds the declared audience against it, as `declare` does; without it nothing is compared. The default; `declare` runs it.                                                                                                                                                                                                              |
| `init`              | Writes the first draft of a repository's switch to the pipeline where it is missing: the declaration, the caller `.github/workflows/nebensound.yml`, the Dependabot configuration and the minimum files every repository holds, from the answers given as arguments or, on a terminal, asked for, with a `TODO(init)` marker for every decision left open, and says what it did. Overwrites nothing. See [Switching a repository to the pipeline](#switching-a-repository-to-the-pipeline). <!-- nebensound:allow(todo) names the marker init writes -->                                                                                                                                                        |
| `new`               | Creates a repository on GitHub and opens its pull request that adds the pipeline: creates it with a first commit that holds no file, sets and reads back the merge settings, clones it, runs `init` on the branch `ci/central-pipeline` with the answers, and when no marker is left and phase 0 passes, commits, pushes and opens the pull request. Checks everything it can before it creates anything, and deletes nothing. See [Starting a new repository](#starting-a-new-repository).                                                                                                                                                                                                                     |
| `tree`              | The annotated tree and nothing else.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `explain <path>`    | What holds for one path and why: for whom the repository is meant, which units contain it, the minimum version of each of them, which commit types count like `feat`, which checks are in force, how its coverage stands.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `dependabot`        | The `.github/dependabot.yml` the declaration and the organization's [Dependabot policy](register.md#dependabot-policy) give: one entry per watched ecosystem, listing the folders that hold its manifests. Reads no history, and prints nothing but a sentence when phase 0 finds an error. `check` warns where the file in the tree departs from it ([`stale-dependabot`](declaration.md#stale-dependabot)).                                                                                                                                                                                                                                                                                                   |
| `plan`              | Which unit runs which check and builds what, and which version each unit carries, as one line of JSON for a matrix to read. With `--pull-request <number> --message <message>`, for a pull request, as `version` reads it. See [The plan](#the-plan).                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `version`           | The version of every unit that carries one, as a table: current version and the version of the commit at hand. `--markdown` prints it as the preparing job `Declare` writes it. See [The versions](#the-versions).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `files`             | The files one check covers in one unit, less what `[[exclude]]` takes out: exactly what the check checks there. One per line, or each ended by a zero byte with `-z`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `run`               | Runs one check over the files `files` names for it in one unit, with the programs `setup` finds or installs, the way a job of the checks runs it: for the checks `asciidoc`, `css`, `dockerfile`, `dotenv`, `html`, `json`, `markdown`, `node-red`, `platformio`, `python`, `rust`, `shell`, `toml`, `typst` and `yaml`. The rust check writes the versions of `--plan <file>` before its package test, or, without it, the versions resolved from the history, for the pull request the variables of a run name as `declare` reads it. Every finding names its file, and its line and column where the program gives them; in a workflow run it is an annotation. See [Running a check](#running-a-check).     |
| `build`             | Runs one build of one unit as the job of its entry does, for the builds `asciidoctor`, `cargo-package`, `cargo-release`, `docker`, `esphome`, `node-red`, `platformio`, `static` and `typst`, and names its artifact as outputs. Each build but `cargo-package` takes the unit's version of `--plan <file>`, or else the version resolved from the history, for the pull request the variables of a run name: `asciidoctor`, `static` and `typst` name the artifact after it, `docker` labels the image with it, `cargo-release` holds the binary's `--version` to it, `esphome` and `platformio` hand it to the code. A unit the plan starts no such build for fails. See [Running a build](#running-a-build). |
| `excluded-packages` | The Rust packages `[[exclude]]` takes out as a whole, each with its reason, as one line of JSON: what the Rust check leaves out of every step, and what `declare` names in the summary of the run.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `write-versions`    | Writes the version of every unit with the version writer `cargo` into its `Cargo.toml`, the path dependencies on it and `Cargo.lock`, and of every unit with the version writer `asciidoc` into the header of its AsciiDoc documents, in the working tree; never committed. With `--plan <file>`, takes the versions from a printed plan instead of the history; without it, resolves them from the history for the pull request the variables of a run name; with `--workspace <path>`, starts from the units of the workspace at that path.                                                                                                                                                                   |
| `setup`             | Finds or installs the programs that the checks the plan starts call, or those of the checks and builds named, as the register pins them: by default it uses those on the computer and installs the pinned version of what is missing; `--pinned` installs every one into its own folder; `--check` changes nothing. See [Setting up the programs](#setting-up-the-programs).                                                                                                                                                                                                                                                                                                                                    |
| `declare`           | The preparing job `Declare`: phase 0, the versions as a table into the log and the summary of the run, held against the records on a pull request, and the plan, the entries of the checks and the matrix of the builds it hands on as outputs of the step. See [The calls of a workflow run](#the-calls-of-a-workflow-run).                                                                                                                                                                                                                                                                                                                                                                                    |
| `job`               | Runs one entry of the check matrix `declare` hands on, when the plan of the commit at hand holds it: the reading checks of every unit, one executing check in one unit, or the repository's own checks. Sets up the programs the entry needs first. See [The entries of the checks](#the-entries-of-the-checks).                                                                                                                                                                                                                                                                                                                                                                                                |
| `gather`            | The one result of a run, from the results of the jobs the closing job `Check` waits for. See [The calls of a workflow run](#the-calls-of-a-workflow-run).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `xtask`             | The repository's own checks, `cargo xtask check --all`, with the toolchain the xtask pins, as the job `Check xtask` runs them. See [The calls of a workflow run](#the-calls-of-a-workflow-run).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `release`           | Writes the records of the versions of the commit at hand, as the job `Publish` does after a push to `main`: for every unit the commit touches, a tag on it and a full GitHub Release, with the archives its build handed on attached first where it publishes to `release-assets`, which it fetches from the artifacts of the run itself. Takes the repository, the token, the run and the summary of the run from the variables of a workflow run. See [The release stage](#the-release-stage).                                                                                                                                                                                                                |
| `schema`            | The JSON Schema of `.nebensound/repo.toml`, derived from the types phase 0 reads it with. Reads no repository. The TOML check assigns the copy in `schemas/`, which `run` compiles in; [their README](../schemas/README.md#nebensound-declarationjson) says how to write that copy again.                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `register`          | The register as Markdown, exactly as [`docs/register.md`](register.md) holds it, which a test compares with this output. Reads no repository.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `ui`                | The same result to walk through. Only in a build with the `ui` feature.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |

Exit code: `0` when there is nothing to report; `1` when the repository has a
problem or cannot be read; `2` when the call itself was wrong. A **warning stops
nothing** — it says that a statement is untrue, not that something is broken.

Everything goes to standard output, including what went wrong. The result is a
log, and a log that stands in two places is read together by nobody; whether
something went wrong is what the exit code is for.

## Switching a repository to the pipeline

`init` writes the first draft of a repository's switch to the pipeline, the
three files a repository needs to call it and the minimum files every
repository holds, each only where nothing stands at its path yet:

- `.nebensound/repo.toml`, with the `#:schema` line, three lines that point
  at [the declaration](declaration.md) and the newest edition
  ([Editions](declaration.md#editions)), from what `init` recognises in the
  files Git tracks and from the call;
- `.github/workflows/nebensound.yml`, the caller of
  [the README](../README.md#calling-the-pipeline), named `nebensound` and pinned
  to the tag of the release this tool belongs to (see
  [Calling the workflow](calling.md#pinning)). The tool holds the caller as one
  template, which a test holds to the README's line for line, but for the name
  and the pin;
- `.github/dependabot.yml`, what [`dependabot`](#calls) prints for the
  declaration in place, the draft `init` has just written included, also while
  it still holds markers: the folders follow from the units, their pipelines
  and the exclusions alone. A file at `.github/dependabot.yaml` counts as one in
  place. Where no declaration that reads is in place, because the one there
  does not read or the draft could not be written, it writes none;
- each [minimum file](declaration.md#missing-minimum-file) the repository does
  not hold, at the path that finding names, from a template the tool carries
  beside the caller's.

The minimum files, and what `init` writes into each:

| File                 | Written as                                                                                                                                                                                                                                                                                                                                                    |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `README.md`          | A skeleton: the repository's name as its title, what the repository is for (`--purpose`) or a marker, a section that links the organization's coding guidelines and `AGENTS.md`, and a section on the licence that links the licence file that counts, a tracked one before one Git does not track, the first in name order where several do, else `LICENSE`. |
| `LICENSE`            | The licence `--license` names: the text of the EUPL-1.2, this repository's own `LICENSE`, or the organization's proprietary notice, without a year. Otherwise a marker alone; `init` writes no other licence.                                                                                                                                                 |
| `AGENTS.md`          | Complete: the coding guidelines apply, and the file is where the rules of the repository alone go. It states none.                                                                                                                                                                                                                                            |
| `.github/CODEOWNERS` | A skeleton: the owners of every file (`--owner`), or a marker.                                                                                                                                                                                                                                                                                                |
| `.gitignore`         | Complete, the same text for every repository: the build output and caches of Rust, Python and C or C++, local environment files but their examples, and the files of editors and operating systems.                                                                                                                                                           |
| `.editorconfig`      | Complete, the same text for every repository, as the pipeline's formatters write: UTF-8, line feeds, a final newline, no trailing white space, two spaces, four for Rust and Python, and tabs in a `Makefile`.                                                                                                                                                |

The name in the title is the one `check` takes from Git, the last part of the
address of `origin`, else the name of the repository's folder. The link to the
coding guidelines is the first address the defaults hold under `[guidelines]`,
so neither file gets
[`missing-guidelines-reference`](declaration.md#missing-guidelines-reference).
A minimum file counts as there wherever `missing-minimum-file` counts it, under
every name and in every folder GitHub honours: a file Git tracks, or one it
could track, which Git lists as neither tracked nor ignored. A folder never
counts, and neither does a file the repository's ignore files name, or the
`.gitignore` `init` is about to write. Anything that stands at the path `init`
would write is left alone as well; the report names both under "Left alone".
Each marker
stands on a line of its own, which the answer replaces. Each file passes the
checks of the base set as it is written, and still does once each marker is
answered: the Markdown check's case `what-init-writes` runs the README and
`AGENTS.md` as `init` writes them with every answer given, with Prettier's
options taken from the `.editorconfig` beside them, and a test holds the case
to what `init` writes.

It never overwrites a file, so a second run writes nothing. A file whose write
fails halfway is removed again, so that the next run writes it whole. Where
neither the tree, the call nor an answer
([The answers](#the-answers-of-init)) takes a decision, it writes a
`TODO(init)` marker into the file, <!-- nebensound:allow(todo) names the marker init writes -->
followed by what is open, and names it in its report;
[`check`](declaration.md#unresolved-init-marker) reports every such marker left
in a file of the repository as an error, with its line and column, also in a
file an exclusion takes out when it stands at a path `init` writes, such as
`LICENSE`. It stages, commits and
pushes nothing, starts no program but Git, and uses no network.

What the declaration says, and where it comes from:

| Field                 | Written as                                                                                                                                                                                                                                                                                                                                                                     |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `audience`            | The answer of `--audience`. Otherwise `"public"` with `--visibility public`, the only audience a public repository can have ([`mismatched-audience`](declaration.md#mismatched-audience)). With `private` or `internal`, a marker for `"internal"` or `"customer"`; without `--visibility`, a marker for all three. GitHub's visibility is taken from the call, never guessed. |
| `minimum-version`     | Above the highest release that the tags on commits `HEAD` contains record, read as phase 0 reads the records of the repository, `vX.Y.Z` and `vX.Y.Z-pre.N`: the next patch above a full release, the three numbers of a pre-release. Left out where no such tag stands; a marker where no version follows the tag.                                                            |
| the pipeline          | The preset the files at the root fit, with the reason in the report: Rust by `Cargo.toml` (no `[package]`: `rust-workspace`; beside `deploy/Dockerfile`: `rust-service`; with `src/main.rs`, a file below `src/bin/` or `[[bin]]`: `rust-binary`; otherwise `rust-library`), then `uv.lock` beside `deploy/Dockerfile`: `python-service`.                                      |
| publication           | Nothing: a preset that publishes is written out as `[repo.pipeline]` with `publish = false` and its version writers, checks, build and Dependabot ecosystems, a decision the report names, without a marker. With `--publish`, and for a preset that publishes nothing, the preset is written by its name.                                                                     |
| more presets that fit | The one `--preset` names. Otherwise the first is written, with a marker for each other.                                                                                                                                                                                                                                                                                        |
| no preset fits        | `pipeline = "none"`: only the base set runs, and the report names the files no check covers yet, by the check that would cover them.                                                                                                                                                                                                                                           |
| components            | The packages `--component` names, each `[component.<name>]` named after its folder, with its path and the Rust preset its manifest fits, written as for the repository with `publish = false`. `--no-components` declares none. Otherwise, where Cargo packages stand below the root, a marker lists their folders: each can be a component of its own, with its own version.  |

The caller of a tool that belongs to no release, one built from source that
prints `0.0.0` or the build of a pull request, carries a marker on the line of
its reference:

```yaml nebensound:allow(todo) the line init writes into a caller it cannot pin
uses: Nebensound/pipeline/.github/workflows/nebensound.yml@TODO..init # TODO(init): pin the tag of a release of the pipeline, vX.Y.Z; this nebensound-repo belongs to no release
```

The file stays a valid workflow, but no branch, tag or commit can be named
`TODO..init`, so a run of it fails at once.

### The answers of `init`

What a person decides, `init` takes as an answer: as an argument, and on a
terminal by asking. Each argument goes into one file:

| Argument                                               | What it answers                                             | File                    |
| ------------------------------------------------------ | ----------------------------------------------------------- | ----------------------- |
| `--audience <public\|internal\|customer>`              | For whom the repository is meant.                           | `.nebensound/repo.toml` |
| `--preset <name>`                                      | Which of the presets that fit is written.                   | `.nebensound/repo.toml` |
| `--publish`                                            | The preset written publishes where it publishes by default. | `.nebensound/repo.toml` |
| `--component <path>`, repeatable, or `--no-components` | Which of the Cargo packages below the root are components.  | `.nebensound/repo.toml` |
| `--purpose <text>`                                     | What the repository is for, one line.                       | `README.md`             |
| `--owner <@user or @organization/team>`, repeatable    | Who owns `*`.                                               | `.github/CODEOWNERS`    |
| `--license <eupl-1.2\|proprietary\|open>`              | The licence; `open` leaves the marker.                      | `LICENSE`               |

An answer given empty leaves its marker, as `--license open` does. A folder
or an owner named twice, by arguments or in one answer, is written once:
`crates/a/` names the folder `crates/a` does, and owners that differ only in
the case of ASCII letters are one, as on GitHub. The first spelling is
written.

The purpose is written as text: every ASCII punctuation character in it is
escaped with a backslash, but punctuation of a sentence stays. That is `,`
`;` `'` and `-` directly behind a letter; a run of `.` `?` `!` and `)`
directly behind a letter, with white space or the end of the line behind it,
unless the letters before it are `www`; and `(` behind white space with a
letter after it. A run of spaces becomes one space, as Prettier writes it.
Markdown therefore reads none of the line as a heading, a list, a link,
emphasis, code, HTML or a bare web address, Prettier leaves the line as it
stands, and no marker of an open task and no allowance can form in it. What
GitHub does after reading the Markdown, no escape prevents: when it shows the
README, it still links a web or e-mail address and shows an emoji code such as
`:rocket:` as the emoji.

An answer that contradicts the repository or another answer is a wrong call,
exit code `2`, and `init` names every such answer and writes nothing: an
audience that does not fit `--visibility`, a preset that does not fit, a
component that is none of the packages found, or whose folder's name no
component can have, or that shares its name with another, a purpose of more
than one line or with another control character, an owner that is neither
`@user` nor `@organization/team`, `--publish` without a preset written that
publishes, and an answer whose file `init` does not write, since a file in
place is never changed. Where the preset is still to be asked on a terminal,
`--publish` is refused only where no preset that fits publishes, and the
question takes only a preset that does.

On a terminal, where standard input and standard output both are one, `init`
asks for each answer the call does not give, and only where its file is
written, one question each, with its choices: the audience while the
declaration is drafted and `--visibility` is not `public`, the preset where
more than one fits, the publication where the preset written publishes, the
components where packages stand below the root, then the purpose, the owners
and the licence. Several owners or components are separated by spaces, and
`none` declares no component. Publication defaults to no. The licence
defaults to `eupl-1.2` for the audience `public` and to `proprietary` for the
others, the audience as answered, as `--visibility public` gives it or as the
declaration in place names it; while the audience is open, the licence has no
default. No other question has one, and an empty answer leaves the marker. A
question reads its answer as the argument does and checks it the same way,
so both write the same files; an answer that does not read is asked again.
The end of the input leaves what is not answered as if it had not been asked.
Without a terminal nothing is asked. The pin of a tool that belongs to no
release and a tag no version follows stay markers: no answer resolves them.

The report names what was written complete and what was written with markers,
what was left alone and why, what was recognised and from what, every marker
with its file, line and column, the files no check covers yet, a minimum file
the repository does not hold because `init` could not write it, and the
workflows `init` did not touch, which it deletes none of. It ends with the
next steps: take the decisions the markers name, add the files, since phase 0
reads only what Git tracks, run `check`, decide about the workflows it did not
touch, and open the pull request. Then the steps of the organization's owner on
the day the repository switches: the
[merge settings](repository-settings.md#every-repository-of-the-organization)
and [the steps of that day](organization/README.md#the-day-a-repository-switches).

Exit code: `0` when it ran, markers or not; `1` when the repository or the
central data cannot be read, or a file cannot be written, which the report
names; `2` when the call was wrong.

## Starting a new repository

`new <owner>/<name> --visibility <public|private|internal>` starts a
repository of the organization in one call: afterwards it exists on GitHub
with the settings every repository carries, and its first pull request adds
the pipeline. It takes every answer `init` takes as an argument
([The answers](#the-answers-of-init)) and hands them on to `init`. Two of them
have a default here that `init` alone does not have, since the repository is
new and holds nothing of anyone else: the licence follows from `--visibility`
alone (`eupl-1.2` for `public`, `proprietary` for `private` and `internal`,
which allow only the audiences `internal` and `customer`), and the owner is
the account signed in to gh. Both are written without a question; the report
names them with the argument that changes each, and `--license open` and
`--owner ""` leave their markers. On a terminal it asks for the other answers
`init` would ask for, once every check below has passed and before anything is
created.

It acts through the gh and the Git of the person who runs it, with their
rights; gh is a program only `new` starts. The tool reads, prints and writes
no token: each call of Git that reaches GitHub gets gh as its only credential
helper on its own command line (`-c credential.helper=`, then
`-c credential.helper=!gh auth git-credential`), and no configuration of the
computer is changed. Git is asked nothing on a terminal
(`GIT_TERMINAL_PROMPT=0`), and neither is gh (`GH_PROMPT_DISABLED=1`).

Before it changes anything, it checks, and stops with the reason otherwise:

1. the name conforms (`nonconforming-name`) and the owner is an account of
   GitHub, and the answers do not contradict each other, as `init` holds them
   against a repository that holds nothing yet, without looking into the
   folder: these end the call with exit code `2`;
2. Git and gh are on the `PATH`, gh is signed in (`gh api --include user`),
   and Git knows a `user.name` and a `user.email` to commit with;
3. the sign-in has the scopes `repo` and `workflow`, where GitHub names the
   scopes of a token (a classic token; a fine-grained one names none);
4. the person may create a repository of this visibility in the owner: it is
   their own account (which holds no `internal` repository), they administer
   the organization, or the organization lets its members create repositories
   of this visibility (`members_can_create_<visibility>_repositories`). Where
   GitHub shows no membership (a 404), the owner is no organization the person
   belongs to, or the sign-in may not read memberships: a classic token needs
   the scope `read:org` for that;
5. no repository of that name exists;
6. the folder it clones into does not exist or is empty: the folder `-C`
   names, or else a folder of the repository's name in the one the call runs
   in.

Then, in this order:

1. It creates the repository with the visibility named, clones it, and pushes
   a first commit to `main` that holds no file,
   `chore: create the repository`, so that a pull request can target the
   branch and `init` finds nothing it would have to leave alone.
2. It sets the merge settings of
   [every repository of the organization](repository-settings.md#every-repository-of-the-organization)
   and reads them back as that document does. The values stand in one place in
   the tool, which a test holds to the document. A value that reads back
   otherwise stops the run.
3. It creates the branch `ci/central-pipeline` in the clone.
4. It runs `init` there, with the answers. Its report names what it wrote
   and found, without its next steps and without the steps of the
   organization's owner: `new` takes those over and says what is left.
5. When no marker is left, it adds the files and runs phase 0 as
   `check --visibility` does. When phase 0 passes, it commits them as
   `ci: add the central pipeline`, pushes the branch and opens the pull
   request with that title against `main`. Once GitHub has taken that call,
   the pull request counts as open, also when GitHub's answer names no address
   for it. Otherwise it stops after `init`,
   whose report names the markers, or after phase 0, whose report names the
   findings.

When a step fails after the repository was created, the report names the step,
the reason, what stands on GitHub and in the clone by then, and what is left to
do. When the call that creates it fails with a status of 4xx, GitHub refused
it, and the report says that this run created nothing. When it fails
otherwise, after a timeout, with an error of GitHub's or with no status, the
report says that it is unknown whether the repository exists and names its
address on GitHub. Nothing is deleted, and a run that stopped is not resumed:
what is left is done by hand. The report names what was created, the settings
as read back, the branch and the pull request. For a repository of an
organization that was created, it adds that the
[steps of the day a repository switches](organization/README.md#the-day-a-repository-switches)
do not apply, since the repository carries `pipeline = central` from its
creation and has no ruleset of its own, also when the run stopped; a personal
account has no repository properties, so the report of a personal repository
leaves that out.

Exit code: `0` when the pull request is open; `1` when the run stopped before
it, before or after the repository was created; `2` when the call was wrong.

## The plan

`plan` turns the answer of phase 0 around: not what holds for a file, but what
a run has to start, and where.

```json
{
  "audience": "public",
  "checks": [
    { "check": "json", "kind": "repository", "name": null, "path": "." },
    { "check": "rust", "kind": "component", "name": "tool", "path": "tool" }
  ],
  "previous_audience": "public",
  "units": [
    {
      "build": null,
      "checks": ["json", "markdown", "toml", "yaml"],
      "kind": "repository",
      "name": null,
      "path": "."
    },
    {
      "build": "cargo-package",
      "checks": ["rust"],
      "kind": "component",
      "name": "tool",
      "path": "tool"
    }
  ],
  "versions": [
    {
      "current": "0.3.2",
      "kind": "repository",
      "name": null,
      "path": ".",
      "prefix": "v",
      "targets": [],
      "version": "0.3.2",
      "writers": []
    },
    {
      "current": "1.5.2",
      "kind": "component",
      "name": "tool",
      "path": "tool",
      "prefix": "tool-v",
      "targets": ["crates.io"],
      "version": null,
      "writers": ["cargo"]
    }
  ]
}
```

Printed as one line, with the keys in alphabetical order; broken here to be
read, and `checks` shortened. It is written by `serde_json`, so a path holding
quotes or control characters cannot break the JSON. `units` is
every unit phase 0 resolved, repository first. `checks` is the same thing flat —
one entry per check that is started — because a matrix takes a list and cannot
unfold a list inside one. The repository has no name; its records carry only
the prefix `v`.

`versions` is one entry per unit that carries a version, in the order of
`units`: `prefix` is what the names of its records, its tags and releases,
start with, `current` its current version, the highest one the history gives a
commit of the line up to the commit at hand (`null` before the first commit
that touches the unit),
`version` the version of the commit at hand, `null` when the commit does not
touch the unit, `writers` the version writers the unit selects, and `targets`
the publish targets its artifact goes to, `[]` for `publish = false`. `current`
is what the version writer `cargo` requires of a path dependency whose unit
the commit does not touch, where a package that gets a version needs it. The
release stage on `main` releases each unit whose `version` is not `null` in
full under its `prefix`, and `Check files` fails for every entry of `targets`
the tool does not carry out. How they are resolved from the history is
described in [the reference of the declaration](declaration.md#versions).

`audience` is for whom the repository is meant, as the declaration at hand
says (see [the reference](declaration.md#audience)), and
`previous_audience` what the declaration of the commit before it on the line
says, `null` when that commit names none or there is none. On a pull request
into `main` that is the tip of `main`, so Declare names a change of the value in
the summary of the run from the two.

`--pull-request <number> --message <message>` builds the plan for a pull
request, reading `HEAD` the way [`version`](#the-versions) does: every `version`
is then the one the squash merge would get, with `-pr.<number>` behind it, such
as `1.5.3-pr.17`, and so is the `current` of a unit the pull request
touches, which is that version. The `current` of a unit it does not touch
carries no suffix. Declare builds the plan this way on a pull request, so that
the version writers write what a merge would publish.

A check runs **once, at the outermost unit it is in force for**. The base set is
in force everywhere, so it runs at the repository; a check a unit declares
covers everything below it, so a unit inside that names it again starts no
second run over the same files. A unit can therefore stand in the plan with no
checks of its own.

A build is never shared: `build` names the one build a unit starts, or is `null`.
Only a unit that carries a version of its own builds, because its artifact is
released under that version. A unit with `versioning = "none"` builds nothing,
and one that generates children leaves the building to them — also with
`self-and-child-*`, where it carries a version beside theirs, since its build
would cover their files a second time.

A repository with errors gets no plan, only a sentence and exit code `1`: a plan
read off a broken declaration would start the wrong things.

## The versions

`version` prints the same versions `plan` lists, as a table to be read:

```text
Versions

  Unit            Path  Current  This commit
  the repository  .     0.3.2    0.3.2
  component tool  tool  1.5.2    none
```

`Current` is the highest version the history gives a commit of the line up to
the commit at hand, `none` before the first commit that touches the unit;
`This commit` the version of the commit at hand, `none` when the commit does
not touch the unit. `--markdown` prints the same rows
as a Markdown table with a short legend, which the preparing job `Declare`
writes into the summary of the run. The repository always carries a version, so the table
is never empty.

`--pull-request <number> --message <message>` reads `HEAD` as the merge commit
GitHub builds for a pull request, which carries a message of GitHub's and
contains the commits of the branch. It stands for the commit the squash merge
would put on the base branch instead: one parent,
the first parent of `HEAD`, the changes of `HEAD` against it, and the message
given, which the job takes from the title and the description of the pull
request. Every version is then the one that merge would get, with
`-pr.<number>` behind it, and so is the current version of a unit the pull
request touches; the column is called `This pull request`. Both options go
together.

For a pull request the call also holds what its merge would publish to a
registry against the records. For every unit the pull request gives a version
that publishes to a target with `dependencies-by-version` in the register, the
units its package requires by path are found as `write-versions` finds them,
followed through, without writing anything. Each one the pull request does not
touch must have a tag `<prefix><current>`; otherwise the error
`unreleased-requirement` names the package, the unit, the version and the way
out, and the call exits with `1`. A manifest it reads that is not TOML ends the
call with exit code `1` and the reason, as with `write-versions`. Without
`--pull-request` nothing is held to it.

A repository with errors gets no table: the sentence that there are no versions,
every finding, and exit code `1`, as with the plan.

## Writing the versions

`write-versions` carries out the version writers `cargo` and `asciidoc`: the
writer `cargo` when a unit selects it or none selects `asciidoc`, then the
writer `asciidoc` when a unit selects it. No manifest in the tree carries
a version, and Cargo cannot take one from outside, so the version of the plan is
written into the working tree before something builds with it, and never
committed. Every unit of the plan with the writer `cargo` that the commit at
hand touches gets the version of the commit, `-pr.<number>` behind it in a plan
built for a pull request. A unit the commit does not touch gets a version only
where a package that gets one depends on it by path, followed through the path
dependencies of each unit that gets one: `current`, its current version. No
tag is read for it, so a repository without any tag gets its versions written
from its first commit on. With that version it sets `package.version` in the
unit's `Cargo.toml`, gives every path dependency on that package anywhere in the
repository that version as its requirement, and sets the package's entry in the
workspace's `Cargo.lock`, together with every entry that names it with a
version. Every other workspace that reaches the package through path
dependencies, directly or through another package, gets its `Cargo.lock` brought
in line the same way: one that excludes the package, one beside it, or a `fuzz/`
folder with a workspace of its own. Nothing else changes, and
`cargo build --locked` passes afterwards.

Any other unit with the writer gets nothing: its `Cargo.toml` stays as it is,
apart from the entries of the `[workspace.dependencies]` it holds as the root
of a workspace that a member that gets a version inherits, and without a
version the package test of the Rust check does not package it.

The path dependencies followed are those in `[dependencies]`,
`[dev-dependencies]` and `[build-dependencies]`, also per platform or through
`workspace = true`: `cargo package` refuses a dependency without a version, or,
for a dependency of its tests, drops it from the package, so that the packaged
tests that use it would not compile. A path dependency on a package that
carries no version at all, a unit with `versioning = "none"` or one that does
not select the writer `cargo`, is left to Cargo: the call raises nothing of its
own, and the package test fails with Cargo's message. So is one on a unit that
no commit has touched yet, which has no current version to be written.

With `--workspace <path>`, only a touched unit that belongs to the workspace
Cargo finds at that path gets the version of the commit on its own account. A
workspace of its own in a folder below, one the workspace excludes or never
names, does not belong to it. Their path dependencies are followed wherever they
lie: a unit they reach gets its current version, which is the version of the
commit when the commit touches it. The package test of
The Rust check starts from its workspace this way, so that what another workspace
of the repository needs cannot fail it. A path that is not one inside the
repository ends the call with exit code `2`.

The workspace is found the way Cargo finds it: the package's own folder when
its manifest has a `[workspace]`, else the folder `package.workspace` names,
else the nearest folder above it whose `Cargo.toml` has a `[workspace]` that
does not exclude it or names a folder in `package.workspace`, else the
package's own folder. A `[workspace]` that excludes the package does not end
the search, and an entry of `members` that names the package keeps it in
although `exclude` covers it. The dependents are all `Cargo.toml` files Git
tracks, inside that workspace or outside it; one that is not TOML is passed
over. Every change goes through `toml_edit`, so comments, blank lines and the
order of keys stay, and a file whose text does not change is not written: a
second call changes nothing.

The writer `asciidoc` writes the version of every unit with it that the commit
at hand touches into the header of each of its AsciiDoc documents that has a
title, as `:revnumber: <version>`: the last attribute entry of `revnumber` in
the header outside every condition becomes that line, or it is added at the end
of the header, above a condition the header ends in (see
[the README](../README.md#the-version-writer-asciidoc), which also names what
the text cannot settle; `build asciidoctor` fails on a page where Asciidoctor
reads another version, see [Running a build](#running-a-build)). `--workspace`
does not narrow it. A document that cannot be read or is not UTF-8, and a unit
that gets a version and holds no document of its own in which the writer reads
a title, each end the call with exit code `1` and a line that names it, and
then no document is written.

```text
component app: the package app at crates/app gets 1.4.1 (workspace root: .).
component lib is not touched by this commit: the package lib at crates/lib gets its current version 1.2.0 (workspace root: .).
component log is not touched by this commit and no commit has touched it yet, so it has no version to be written.
component cli is not touched by this commit, and no package that gets a version depends on it by path, so nothing is written for it.
Wrote Cargo.lock.
Wrote crates/app/Cargo.toml.
Wrote crates/lib/Cargo.toml.
```

Without `--plan` the versions are resolved from the history, as `plan` resolves
them, for the pull request the variables of the run name; the job of a build
writes them so, from the whole history its checkout holds.
A repository with errors gets nothing written, only a sentence and exit code
`1`. A manifest or lockfile that cannot be read, is not TOML or cannot be
written back, and a unit whose `Cargo.toml` holds no package with a name, end
the call with exit code `1` and the reason.

## The release stage

`nebensound-repo release` is the release stage on `main`, all of it: the job
`Publish` checks the repository out with its whole history, gets the tool, and
makes this one call. The call fetches the artifacts of the run's builds that a
release takes itself, whatever number of them the run has. It reads the
version of every unit from the history, as phase 0
does, and every unit the commit at hand touches gets its records: a
lightweight tag on the commit, named with the unit's prefix and its version,
and a GitHub Release of it, a full one. The release of the repository is the
latest, a component's never is. A unit the commit does not touch gets nothing.

It works in this order, and writes nothing before it has decided for every
unit:

1. A tag of the version that stands anywhere but on the commit at hand stops
   the call with exit code `1`, named, before anything is written: a version
   belongs to exactly one commit.
2. A newer record of the unit, a tag with a higher version on a commit that
   contains the commit at hand, leaves the unit out with a sentence; the call
   stays green.
3. For every unit to release that publishes to `release-assets` and whose
   build the plan starts, the artifacts of the run are held against what its
   release needs, and anything else stops the call with exit code `1`, each
   named, before anything is written. The releases are read first, still
   writing nothing: a release published already takes no archive, so its unit
   asks nothing of the artifacts, and a re-run after the run's artifacts
   expired (the builds keep them for 7 days) leaves it as it is. A draft left
   behind still needs them. For every other such unit, the names in the
   listing of the run's artifacts decide first:
   - every target the register lists for the build has its artifact, named as
     the build names it, `<kind>-<path>@<version>@<commit>@<target>` (a build
     without targets has one, without the last part); one that expired is
     missing, and the finding says that it expired;
   - every artifact of the unit's build, one whose name starts with
     `<kind>-<path>@`, belongs to the version released and to the commit at
     hand, and is for a target of the build.

   Only when the names give nothing to refuse are the artifacts the release
   takes fetched ([Fetching an artifact](#fetching-an-artifact)), and then:
   - each archive holds exactly one plain file at its top, whose name names
     its target: the archive the release takes;
   - the archive of a build of `firmware` is a tar archive compressed with
     gzip, and the release takes the files in it instead: at least one, plain
     files at its top alone, each under a name of its own that GitHub keeps
     (ASCII letters, digits, `.`, `-` and `_`, no dot at the start), and no
     more than 256 MiB in all;
   - no two archives carry the same name.

   Before the names are read, the key for a build the register marks as signed
   is: without `RELEASE_SIGNING_KEY`, or with one that is no Ed25519 private key
   in the PEM form of PKCS#8, the unit is refused, and no message repeats any of
   the key. Each archive is then followed by its signature, a file of 64 bytes
   named like it with `.sig` behind, and the log names the public key it is for
   ([Signed release assets](calling.md#signed-release-assets)). The same archive
   and key give the same signature, so a re-run keeps the one a draft holds.

   Artifacts of other units and of other kinds are passed over and not
   fetched.

   For every unit to release that publishes to `pages`, the names alone
   decide: the artifact of its build of a site is there, has not expired
   and is of the version and the commit, and the run can ask for the OIDC
   token of the job; nothing of the site is fetched (see
   [The publish target `pages`](#the-publish-target-pages)).

   For every unit to release that publishes to `crates.io`, the same holds of
   the artifact of its build `cargo-package`, which holds the crate, and then
   everything else an upload needs, still before anything is written (see
   [The publish target `crates.io`](#the-publish-target-cratesio)).

   For every unit to release that publishes to `ghcr`, the same holds of the
   artifact of its build `docker`, which holds the image's layout; then the
   layout is read as data, and the registry is asked what it holds under the
   image's two fixed tags, still before anything is written (see
   [The publish target `ghcr`](#the-publish-target-ghcr)).

4. The releases are read again before the first write. When a release that
   was published when the call decided is not published any more, the call
   stops with exit code `1`, named, before it writes anything: its unit took
   nothing from its publish targets, and a release of it now would lack it.
   Then, for every unit to release, the tag, unless it stands on the commit
   already, and the release as a draft titled `<unit> <version>` (the
   repository by its name), with the notes GitHub generates against the
   previous record, the unit's tag with the highest version below on a commit
   the commit at hand contains. A first release carries the sentence "The
   first release of `<unit>`, so there is no earlier release to list the
   changes against." instead. A draft an earlier attempt left is taken up, and
   a release that is published already is left as it is.
5. The publish targets, while the releases are drafts that still take files:
   the archives of `release-assets` attached to the unit's draft, each under
   the name of its file, and its signature after it. An asset of that name the draft holds with the same
   SHA-256 is kept; one with another, or whose upload broke off, is deleted
   and the archive uploaded again. An upload that GitHub does not hold under
   that name, uploaded and with that digest, fails the call (an answer without
   a digest as well), and so does any
   call that fails here: no release is published then. Other assets of the
   draft are left as they are. Then the sites of `pages`, each deployed to
   GitHub Pages and waited for until the deployment ends. Then the crates of
   `crates.io`, each uploaded after every crate of the run it requires, and
   then one wait for the index of crates.io to list all of them with the
   checksums of their files. Then the images of `ghcr`, each pushed to the
   container registry with its tags.
6. Every draft published, with `prerelease: false` and the mark of the latest
   release in the same call. A published release that is not immutable gets a
   warning.

A tag is a unit's record when what follows the unit's prefix reads as a version
as strictly as phase 0 reads it; any other tag is passed over. No version is
read from a tag.

It reads from the variables of the run `GITHUB_REPOSITORY` (`owner/name`),
`GITHUB_API_URL`, `GITHUB_TOKEN`, the token that may write, which the workflow
hands to this one step, `GITHUB_RUN_ID`, the number of the run, whose
artifacts it takes, `GITHUB_STEP_SUMMARY`, the file the summary goes to, and
`CRATES_IO_TOKEN`, the token of Trusted Publishing, which the workflow hands
only to a run that publishes to crates.io, `ACTIONS_ID_TOKEN_REQUEST_URL`
and `ACTIONS_ID_TOKEN_REQUEST_TOKEN`, where to ask for the OIDC token of the
job, which the runner sets for a job that asks for `id-token: write`, and
`GITHUB_ACTOR`, the user the token of the run belongs to, which the runner
sets for every step; without it the owner of the repository stands in, and
`RELEASE_SIGNING_KEY`, the private key for the assets of a signed build, which
the workflow hands to this one step. Without one of the first four the
call is wrong (exit code `2`), and so it is with a control character in any
of them, or with a `GITHUB_RUN_ID` that is no number of a run, digits alone.
Phase 0 errors release nothing. The addresses of crates.io stand
in the tool, `https://crates.io` for the web API and `https://index.crates.io`
for the sparse index; `NEBENSOUND_CRATES_IO_API` and
`NEBENSOUND_CRATES_IO_INDEX` name others, which only the test cases do, for a
double of them. Each accepts a loopback address of the computer with a port
and nothing else; any other value stops the call by name (exit code `2`)
before anything is read or written, so that no setting of a run can send the
token to another host. The container registry is `https://ghcr.io`, and
`NEBENSOUND_GHCR_REGISTRY` names another, held to the same rule.
`NEBENSOUND_PAGES_WAIT` shortens the wait for a
deployment to GitHub Pages to the seconds it names, which only the test cases
do; it may be set only where `GITHUB_API_URL` is a loopback address of the
computer with a port, and holds a whole number, or it stops the call by name
(exit code `2`).

It talks to the API through curl, as `setup` downloads: the tool links no HTTP
or TLS library. curl is called as `curl --disable --config -` and reads the
whole request, the token's header among it, from its standard input, so the
token stands on no command line a process list shows and in no log. An archive
is uploaded the same way, curl streaming the file named in its configuration, to
the address GitHub gives the draft for its assets (`upload_url`). A request
may use HTTPS only, or plain HTTP to a loopback address of the computer, read
as a whole: `http://`, a host among `127.0.0.1`, `localhost` and `[::1]` with
nothing before it, a port, and at most a path, with no query, fragment or
white space, so that nothing before or after the host can name another one
(`http://127.0.0.1:80@registry.example` names `registry.example`). There
nothing travels over a network, and only a double of a service in a test
answers. Every call is made once: a failed call fails the stage, and
a re-run takes up what it left. Everything goes into the log, a finding as an
annotation in a workflow run, and the summary of the run lists every unit with
what it got.

### Fetching an artifact

The artifacts of the run are data, and hostile: a build that handed one on ran
code of the repository, and could hand on anything under any name. The tool
reads the listing of the run,
`GET /repos/<owner>/<name>/actions/runs/<run>/artifacts`, every page of it,
once, when the first unit asks for it, and not at all when no unit does. A listing that cannot be fetched or does not read as one, each
artifact with its number, name, size (`size_in_bytes`) and whether it expired
(`expired`), fails the call by name before anything is written. The tool
looks up only names it works out itself; a name from the listing decides what
is found and is never part of a path. Of several artifacts of one name, as a
re-run of a build job leaves them, the one created last counts, the one with
the highest number, as `actions/download-artifact` takes the latest.

Each artifact a release takes is fetched in two calls. The first,
`GET /repos/<owner>/<name>/actions/artifacts/<number>/zip`, goes to the API
with the token and answers with a redirect to the storage that holds the
archive; curl does not follow it, so the token goes to the API's host alone.
The second fetches the address the redirect names without any token, and only
an `https` address (plain HTTP to a loopback address only where the API
itself answers there, as a double in a test does); any other address, and one
with white space or a control character, fails by name. The address is
signed, so it appears in no message: when curl fails on the second call, the
message names curl's exit status and leaves out curl's own message, which can
name the address. curl reads no address of the stage as a pattern
(`globoff`), so `[]{}` in one stay as they are. Everything below fails by name, the artifact named, before
anything is written:

- the listing names no digest (`digest`) of the archive, or one that is no
  SHA-256 (`sha256:` and 64 hexadecimal digits);
- the listing names an archive larger than the limit of the unit, where one
  holds: 64 MiB for a crate of `crates.io`; it is not fetched then;
- the API refuses the first call or answers without a redirect, or the
  storage answers with another status than `200`;
- the archive is larger than the listing says: the tool counts the bytes as
  they arrive and stops the download once more arrived than the listing
  names, whether the answer announced its size or not; or it is smaller;
- its SHA-256 is not the one the listing names;
- it does not read as ZIP, or holds anything but exactly one entry: a plain
  file at its top, whose name is UTF-8 text without a control character, and
  exactly one normal part of a path without a backslash, so neither `.` nor
  `..`, nor a name with a separator, a root or a drive. A second entry, also
  one of the same name, a folder, a link or any other entry the Unix mode
  names as no plain file, and a name with a path fail;
- the file is larger than the limit of the unit, as the entry declares it; it
  is not unpacked then;
- the file unpacks to more than its entry declares, or its checksum does not
  match: the reader of the archive stops there.

An archive is written, as it arrives, to a file of its own in a folder the
tool creates for the call in the temporary folder of the computer, outside the
checkout, which only its user may read and which is removed when the call
ends. Its SHA-256 is taken on the way, so no call holds an archive in memory
whole. Its one file is unpacked from there under its name, each into a folder
of its own named by a number in the same folder, and the archive is removed
then. Nothing of an artifact is started.

### The publish target `crates.io`

A unit that publishes to `crates.io` has the crate its build `cargo-package`
packaged and tested uploaded by the tool itself, with the registry's publish
call (`PUT /api/v1/crates/new`): the length of a JSON header as a
little-endian 32-bit number, the header, the length of the file the same way,
and the file as it is. Nothing is packaged, no toolchain runs, and Cargo is not
started: `cargo publish` packages again, in the repository's tree, where files
of the repository name programs for Cargo to start.

The `.crate` file is data, and hostile input: the build that made it ran code
of the repository. The tool reads it itself, gzip and then tar, in memory,
with a bound before anything loads it whole, from its first byte to its last,
and unpacks nothing to disk. It refuses, by name and before anything is
written, a file larger than 64 MiB, one that unpacks to more than 512 MiB, a
manifest or readme larger than 10 MiB, a file whose name is no
`<name>-<version>.crate` with a valid name of a crate (an ASCII letter, then
at most 63 ASCII letters, digits, `-` and `_`), what is no gzip-compressed
tar, a compressed stream that is cut off, a second compressed stream after
the first, data after the end of the archive other than the zeros that pad
it, an entry that is no plain file (a link, a folder, a PAX global header, a
sparse file), an entry outside `<name>-<version>/` or whose path, renamed by a
long-name or PAX header or not, is absolute or holds an empty part, `.`, `..`,
a backslash, a control character or what is no UTF-8, two entries of one path, two
manifests at the root whatever their capitals (`Cargo.toml` and
`cargo.toml`), a missing `<name>-<version>/Cargo.toml`, one that is no TOML or
names another package or version, and a readme the manifest names that the
file does not hold or that is no UTF-8.

The JSON header holds every field Cargo's reference of the registry web API
lists (`name`, `vers`, `deps`, `features`, `authors`, `description`,
`documentation`, `homepage`, `readme`, `readme_file`, `keywords`,
`categories`, `license`, `license_file`, `repository`, `badges`, `links`,
`rust_version`), filled from the `Cargo.toml` inside the file, and the readme
is the text of the file that manifest names, read from inside the crate.
crates.io reads every field but the name, the version and the readme from
that manifest itself, and refuses a name or a version that differs from it.

Before anything is written, for every unit to release that publishes there:

- a pre-release is not uploaded, and the summary says so: crates.io receives
  full releases from `main` only;
- a unit whose release is published already takes nothing from crates.io
  and asks nothing of it, whether its artifact is still there or not: no
  token, no environment, no listing of the artifacts, no call of the index. A
  release is published only after its crate is in the index with its
  checksum, so a re-run of a finished run ends green without a token;
- the artifact is there and of this version and commit, its archive and the
  file in it no larger than 64 MiB (refused before it is fetched and before
  it is unpacked, see [Fetching an artifact](#fetching-an-artifact)), and
  holds a crate of this version, as above;
- the crate is the unit's: its name, in the name of the file and in the
  manifest inside it, is the `package.name` of the unit's `Cargo.toml` at the
  commit of the run, read as data (no Cargo runs);
- the run holds the token (`CRATES_IO_TOKEN`);
- the environment `stable` is limited to the branch `main` and nothing else:
  the tool reads it with `GET /repos/<owner>/<name>/environments/stable` and,
  for selected branches, its `deployment-branch-policies`, with the token of
  the run (`actions: read`). An environment that does not exist, one open to
  every branch, one limited to the protected branches (which branches those
  are the tool cannot see from there), and one whose policies are anything
  but the one branch `main` stop the stage;
- crates.io knows the crate, under exactly its name, letter for letter (the
  `name` of the lines of its index): Trusted Publishing cannot create one,
  and crates.io refuses a crate whose name differs from the one it holds;
- the version is above every version the index of crates.io lists, yanked
  ones included, or is that very version with the same checksum, as after an
  earlier attempt; a lower one names `minimum-version`, the way out. The index
  is read whole: a line of it without `name`, a `vers` that reads as a
  version, `cksum` and `yanked` fails the stage by name, since a version left
  out could be the highest;
- every normal and build dependency of the crate is on crates.io in a version
  its requirement accepts and that is not yanked, or is a crate of this run
  that goes up earlier and is not yanked; one from another registry is
  refused. A dev-dependency neither orders the uploads nor needs its version
  to exist, since nothing that uses the crate resolves it; its crate has to be
  one crates.io knows, or crates.io refuses the upload.

Then, between the drafts and the publishing of the releases, every crate goes
up, each after every crate of the run it requires. One that crates.io holds
with the same checksum already is left as it is, with a warning where it is
yanked. An upload counts only on a plain success: another status, or a
success whose answer carries `errors`, fails it by the first `detail`. All
crates of the run go up first, one after the other, without waiting for the
index in between: crates.io asks of a dependency only that its crate exists.
Then the tool waits once for the index (`index.crates.io`, the path by the
length of the name: `1/<n>`, `2/<n>`, `3/<first>/<n>`, `<two>/<two>/<n>`) to
list every one of them with the SHA-256 of its file as its `cksum`, asking
every ten seconds for five minutes; an answer that can pass (no connection, a
status of the 5xx kind) is one more attempt of that wait. Another checksum,
another refusal, or a crate not listed in that time fails the stage, and a
re-run ends green once the index lists them. A failed upload ends the stage;
what went up before stands, and a re-run uploads only what is missing.

The token of Trusted Publishing lives 30 minutes, and only the uploads need
it. So the stage starts no upload once 25 minutes have passed since it began:
it fails by name, what went up stands, and a re-run takes up from there. The
job `Publish` has a limit of 30 minutes, the life of the token, whatever the
run publishes; nothing in it needs longer, and no number of crates is
promised. Every request has a limit of time: curl connects within 15 seconds,
a request of the index ends within 30 seconds, the publish call (crates.io
takes a crate of at most 10 MiB) within 120, a call of GitHub within 60, and
the upload of an archive to a release within 600. A request that runs out
fails, named.

### The publish target `pages`

A unit that publishes to `pages` has the site its build, `asciidoctor` or
`static`, handed on deployed to the repository's GitHub Pages by the tool
itself, through the API of GitHub, with the three requests GitHub's own action
`actions/deploy-pages` makes. No action runs for it, and nothing of the site
is fetched, read or started: the build packed the site into one tar file,
`artifact.tar`, in the form GitHub Pages reads, and GitHub reads the artifact
itself.

Before anything is written, for every unit to release that publishes there:

- a unit whose release is published already deploys nothing and asks nothing
  of the artifacts or of the OIDC provider: a release is published only after
  its site is deployed, so a re-run of a finished run ends green;
- the artifact of its build, `site-<path>@<version>@<commit>`, is in the
  listing of the run, has not expired, and every artifact of the unit's build
  is of the version and the commit at hand, as for `release-assets`. A pull
  request's build names its artifact with the version of the pull request,
  `-pr.<number>` behind it, so its site is never taken. Of several artifacts
  of the name, as a re-run of the build job leaves them, the one created last
  counts, the one with the highest number;
- the run can ask for the OIDC token of the job: `ACTIONS_ID_TOKEN_REQUEST_URL`
  and `ACTIONS_ID_TOKEN_REQUEST_TOKEN` are both set, as the runner sets them
  for a job that asks for `id-token: write`.

Then, between the drafts and the publishing of the releases, and before the
crates of `crates.io` go up, each site is deployed:

1. The OIDC token of the job, `GET` of the address
   `ACTIONS_ID_TOKEN_REQUEST_URL` names, with
   `ACTIONS_ID_TOKEN_REQUEST_TOKEN` as its bearer token and no audience, as
   `actions/deploy-pages` asks for it. GitHub Pages takes it as the proof of
   where the deployment comes from. The address is the runner's, so a message
   names it by its variable alone and leaves out curl's own message. Right
   after the token is received, and before any request carries it, the tool
   writes the workflow command `::add-mask::` with it, so that the runner masks
   it in every later line of the log, as `core.getIDToken()` has it masked:
   the runner masks the token of the run and the secrets of the repository on
   its own, but not a token the job is given while it runs.
2. The deployment, `POST /repos/<owner>/<name>/pages/deployments` with the
   token of the run (`pages: write`) and the number of the artifact
   (`artifact_id`), the commit at hand (`pages_build_version`) and the OIDC
   token (`oidc_token`). It names no environment, so GitHub deploys to its
   default, `github-pages`. A refusal fails the stage by name, and the
   finding says that GitHub Pages takes a deployment only when it is turned
   on for the repository, with GitHub Actions as its source.
3. Its status, `GET /repos/<owner>/<name>/pages/deployments/<id>`, every five
   seconds for ten minutes at most, as `actions/deploy-pages` waits at most.
   `succeed` deploys the site, and the summary of the run names its address.
   `deployment_failed`, `deployment_content_failed`, `deployment_cancelled`
   and `deployment_lost` end it in an error and fail the stage by name. Every
   other status is said once in the log, and the wait goes on. A transient
   failure of a read, no answer at all, a status of the 5xx kind or 429 (too
   many requests), is one more attempt of that wait; any other refusal, and
   an answer without a status, ends it.
4. A deployment that does not end in the ten minutes, or whose status cannot
   be read, is cancelled, `POST …/pages/deployments/<id>/cancel`, and fails
   the stage by name, as one that cannot be cancelled does.

A deployment that fails leaves no release published, and a re-run deploys the
site again. The OIDC token goes to curl on its standard input, as every token
does, and the mask is the one place the tool writes it; outside a workflow
run not even that is written. Every request has a limit of time: the
request for the OIDC token ends within 30 seconds, and each call of GitHub
within 60.

A repository has one site: a second unit that publishes to `pages` fails
`nebensound / Check files` by name, before anything is built.

What the cases cannot show is GitHub's side. They hold the tool to the
requests as GitHub's action makes them, against a double. The first deployment
in a repository that adopts the target shows whether GitHub accepts them:

- from the job `Publish`, without an environment on the job;
- from the job `Publish` in the environment `stable`, where the run also
  publishes to crates.io: the job then runs in `stable`, and its OIDC token
  says so;
- with the artifact under the build's name, `site-<path>@<version>@<commit>`
  and not `github-pages`;
- with the names in the tar written without a leading `./` and the folders
  without a closing `/`.

### The publish target `ghcr`

A unit that publishes to `ghcr` has the image its build `docker` built and
tested pushed to the GitHub Container Registry by the tool itself, through the
registry's HTTP API, with the token of the run. No step of the target starts
Docker, loads the image or runs anything from it: the build handed on its OCI
layout as `image.tar`, and the tool pushes that layout unchanged, every blob
the manifest names and then the manifest, whose digest is the image's
identity. The SBOM and the provenance of an image are not written yet
([#391](https://github.com/Nebensound/pipeline/issues/391)).

Each unit has an image of its own, named after the repository:
`ghcr.io/<owner>/<repository>` for the repository and
`ghcr.io/<owner>/<repository>/<component>` for a component, declared or
generated, all in small letters. An image gets three tags:

- the version, `X.Y.Z`, without the unit's prefix, and a pre-release as
  `X.Y.Z-pre[-<name>].N`;
- the commit it was built from, `sha-<the full SHA>`;
- `latest`, for a full release only: a pre-release never moves it.

The tag `pre`, which follows the newest pre-release of the branch `pre`, is not
written yet: the release stage runs after a push to `main` alone until
pre-branches get versions of their own
([#394](https://github.com/Nebensound/pipeline/issues/394)).

The version and the commit are written once and never moved. `latest` never
moves backwards: the stage releases a unit only when no newer record of it
holds the commit, as for every publish target, so a re-run of an older run
pushes nothing. The tags of an image are records the pipeline writes; no
version is read from them.

The layout is data, and hostile input: the build that made it ran code of the
repository. The tool reads it where it lies and unpacks nothing onto the disk:
it reads the tar once, from its first byte to its last, looks only at the
names it works out itself, `index.json` and `blobs/sha256/<hex>`, and takes
the SHA-256 of every blob on the way. No name of an entry becomes a path. A
name and a size are what the header of 512 bytes holds, and the tool shows at
most the first 100 bytes of a name: an extension header, a GNU long name or
long link or a pax header, fails the layout by name before a byte of it is
read. Buildx writes none: its layout holds plain headers, with names of at
most 77 bytes. It
keeps in memory only `index.json` and the blobs of at most 4 MiB that start as
JSON does, with `{`, 16 MiB of them in all, since the manifest is among them.
Before anything is written, for every unit to release that publishes there:

- a unit whose release is published already pushes nothing and asks nothing
  of the artifacts or of the registry: a release is published only after its
  image is pushed with its tags, so a re-run of a finished run ends green;
- the name of its image is one a registry takes: parts of small letters and
  digits, separated by one `.`, one or two `_` or any number of `-`. A
  repository such as `.github` has no such name, and the stage stops by name;
- the artifact of its build, `container-<path>@<version>@<commit>`, is there
  and of this version and commit, as for `release-assets`, no larger than
  4 GiB, and holds `image.tar` and nothing else;
- the layout holds at most 10,000 entries, each a plain file or a folder and
  each there to its last byte; a link of either kind fails, and so do two
  entries of one name and more than 16 MiB of blobs that start as JSON. Its
  `index.json`, at most 1 MiB, names exactly one manifest, an OCI image
  manifest, as the build writes it. That manifest is the entry its digest
  names, of the size the index gives, at most 4 MiB, and its SHA-256 is that
  digest. Every blob it names, its configuration and its layers, is an entry
  of the layout of the size the manifest gives, and its SHA-256 is the digest
  that names it. Every digest is a SHA-256;
- the registry holds neither of the two fixed tags on another image. A tag
  that stands on another digest stops the stage by name: a tag is written once
  and never moved. Deleting that version of the package, when nobody pulled
  it, lets a re-run push the image; raising `minimum-version` past it gives
  the unit a new version. A tag that stands on this image already is kept, as
  after an earlier attempt.

Then, after the crates of `crates.io` are uploaded and listed, every image is
pushed:

1. The registry is asked how to authenticate, `GET /v2/`. It answers with a
   challenge that names the address of its tokens, which has to be on the
   registry's own host: any other address fails the stage by name, and the
   token of the run is not sent. The tool fetches a token for pushing the
   image (`repository:<name>:pull,push`) from there, with the user and the
   token of the run as its basic credential, and writes the workflow command
   `::add-mask::` with it right away, before any request carries it. A token
   is fetched again before it runs out (`expires_in`, a minute when the
   registry names none). A registry that asks for no token gets none.
2. Every blob the registry does not hold, `HEAD /v2/<name>/blobs/<digest>`, is
   copied out of the layout, from the place the tar holds it, into a file of
   the tool's own, hashed again on the way, and uploaded, curl streaming it
   from that file (`upload-file`) with its length:
   `POST /v2/<name>/blobs/uploads/` starts the upload, and the blob goes whole
   to the address the registry names, with its digest. An address on the
   registry's host gets the token; one on another host gets no credential and
   has to be `https`. A digest the registry answers has to be the blob's. When
   both fixed tags stand on the image already, the registry holds every blob,
   and none is asked for.
3. The manifest, byte for byte as the layout holds it and of its own media
   type, is put under each tag still to write, the version, the commit and
   then `latest`: `PUT /v2/<name>/manifests/<tag>`. The registry has to answer
   each with the digest of the manifest in the layout
   (`Docker-Content-Digest`); another digest, or none, fails the stage by
   name: the registry would not hold the image that was tested under that tag.

Right before a fixed tag is put, the tool asks for it once more, since minutes
can pass between the decision and the push: a tag that stands on the image by
then is left as it is, and one that stands on another image fails the stage by
name, and nothing more is written. The registry has no put that holds only
while a tag is absent, so this narrows the time an outside push could slip in
to one request.

A push that fails ends the stage, and no release is published; what went up
stands. A re-run of the failed job `Publish` takes the same artifact again,
completes the push and changes nothing else; a version tag can then stand on
the image while its release is still a draft. A re-run of all jobs builds the
image again, and the build is not reproducible, so the image has another
digest: the stage then finds the version tag on the first image and stops by
name. The ways out are deleting that version of the package, when nobody
pulled it, so that a re-run pushes the new image, or raising
`minimum-version`. What completes such a release is not ruled yet
([#395](https://github.com/Nebensound/pipeline/issues/395)). curl follows no
redirect, so nothing of a request goes to the address a redirect names, and a
redirect fails the request it answers. Every request has a limit of time,
60 seconds for a call and 600 for the upload of a blob, and an answer of the
registry may be 1 MiB at most, its head included; a registry that hangs, breaks
off, or answers with more or with nonsense fails the stage by name. The tool
reads the headers it needs through curl's `%header{}` (curl 7.84 or later).
The summary of the run names the image with its digest and its tags.

The pipeline does not set an image's visibility. A new package is private;
the label `org.opencontainers.image.source` the build writes links it to the
repository, whose access permissions it inherits.
[Calling the workflow](calling.md#publishing-to-the-container-registry) says
how to make an image public.

What the cases cannot show is GitHub's side. They hold the tool to the
registry's HTTP API, against a double. The first push in a repository that
adopts the target shows whether `ghcr.io` answers as the API says: the
challenge of `GET /v2/` with the address of its tokens on its own host, a
token for the token of the run, a `HEAD` of a blob answered with `200` or
`404`, and the address of an upload on its own host.

## The calls of a workflow run

A step of the workflow or of an action is one call of the tool. Five calls
exist for the steps of the workflow: they read the run
from the variables the step hands them through its `env`, never inside a
script, and from those the runner sets for every step. Each writes its
findings as annotations in a workflow run and as lines elsewhere.

In a workflow run every call, those of `check` and `run` included, ends by
listing its findings in the summary of the run, below what else it writes there:
the errors first, then the warnings, each with its message, which names its
place. GitHub shows ten error annotations of a step at most, so
this list and the log are where every finding stands. A step's summary may
hold 1 MiB, so the list takes 512 KiB at most, and its last line says how many
findings it leaves out; the log names those too. The list is a block of code and
holds every message as it stands, so the runner masks a secret in it as it does
in the log. A call without a finding writes
no list, and one that cannot write it fails.

| Variable                                                                | What it says                                                                                                                                                                                                     |
| ----------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `NEBENSOUND_EVENT`, `NEBENSOUND_REF`                                    | The event that started the run and the ref it runs on, handed in for the whole run. Outside a pull request a run on any ref but `main` resolves no version and builds nothing, and `declare` says so.            |
| `NEBENSOUND_PULL_REQUEST`, `NEBENSOUND_TITLE`, `NEBENSOUND_BODY`        | The pull request of the run, empty when there is none. A number that is none is a misuse. `declare` reads it, and so do `run`, `build`, `write-versions` and `job` where they resolve versions from the history. |
| `NEBENSOUND_NAME`, `NEBENSOUND_DEFAULT_BRANCH`, `NEBENSOUND_VISIBILITY` | What the event says of the repository.                                                                                                                                                                           |
| `GITHUB_OUTPUT`, `GITHUB_STEP_SUMMARY`                                  | Set by the runner: where the outputs and the summary go.                                                                                                                                                         |
| `GITHUB_API_URL`, `GITHUB_REPOSITORY`, `GITHUB_TOKEN`                   | For `declare` to ask GitHub for the visibility when the event names none.                                                                                                                                        |
| `CRATES_IO_TOKEN`                                                       | For `release`: the token of Trusted Publishing, which `Publish` hands on only in a run that publishes to crates.io.                                                                                              |
| `RELEASE_SIGNING_KEY`                                                   | For `release`: the private key the assets of a signed build are signed with, which `Publish` hands to this call alone.                                                                                           |
| `ACTIONS_ID_TOKEN_REQUEST_URL`, `ACTIONS_ID_TOKEN_REQUEST_TOKEN`        | Set by the runner for a job that asks for `id-token: write`: for `release`, where to ask for the OIDC token of the job that a deployment to GitHub Pages takes.                                                  |
| `NEBENSOUND_CRATES_IO_API`, `NEBENSOUND_CRATES_IO_INDEX`                | For `release`, in the test cases only: a double of crates.io, a loopback address with a port; anything else stops the call.                                                                                      |
| `NEBENSOUND_PAGES_WAIT`                                                 | For `release`, in the test cases only: the seconds the stage waits for a deployment to GitHub Pages, only for a double of GitHub on a loopback address; anything else stops the call.                            |
| `PATH`, `HOME` (`XDG_CACHE_HOME`, `LOCALAPPDATA`)                       | Where `run`, `build` and `job` find programs, and where `job` keeps the pinned ones.                                                                                                                             |

- **`declare`** runs phase 0 as `check` does, with the name, the default branch
  and the visibility of the event; one the event does not carry is answered by
  the API (`GET /repos/<owner>/<name>`, through curl as the release stage
  calls it, with the read token of the run). When phase 0 passes it reads the
  versions, for the squash merge of the pull request if there is one, and on a
  pull request holds them against the records as `version --pull-request`
  does. It prints the table of `version` into the log and its Markdown into
  the summary; with a finding, which instead, and then it fails and hands
  nothing on. In a run off `main`, outside a pull request on another branch
  or a tag, as after a push to a pre-branch, it shows no table and says why
  no version is resolved, as a notice and in the summary. Then it prints the
  plan, for the squash merge of the pull request if there is one, names a
  change of the audience on a pull request as a notice and in the summary,
  names every excluded package with its reason as a notice, and prints the two
  matrices: the entries of the checks and the entries of the builds, each of
  which runs `job` with its entry (see
  [The entries of the checks](#the-entries-of-the-checks)). They are its
  outputs `entries` and `builds`, one line of JSON each, beside `crates-io`:
  `true` when a unit that publishes to crates.io gets a version of the run
  that is a full release, else `false`, which decides whether `Publish` runs in
  the environment `stable` and gets a token for crates.io. The plan stays in
  the log. With errors of phase 0 or of the versions nothing is handed on.
- **`gather --declare <result> --checks <result> --builds <result> --planned <json>`**
  turns the results GitHub gives the jobs (`success`, `failure`, `cancelled`,
  `skipped`) into the one result a ruleset can require. It passes only when the
  preparing job and the jobs of the checks passed, since the preparing job
  always hands on the entry of the reading checks and jobs that did not run are
  no pass, and when the jobs of the builds passed or the entries of the builds
  Declare handed on (`--planned`) are empty, as in a run off `main`, which it
  says. It does not repeat which check or build failed, but says where
  to look.
- **`xtask`** runs `cargo xtask check --all` at the repository root with the
  toolchain the xtask pins: the `rust-toolchain.toml` (or `rust-toolchain`) in
  `xtask/`, else the one at the root, installed through rustup. An xtask that
  pins none fails before anything runs. rustup and Cargo start under
  [the rule for the Rust toolchain](#starting-the-rust-toolchain).

- **`job <entry>`** runs one entry of the check matrix or of the build matrix:
  see [The entries of the checks](#the-entries-of-the-checks).

No step hands on the plan. Without `--plan`, `run`, `build`, `write-versions`
and `job` resolve the versions from the history, and on a pull request they
read it from the variables of the run as `declare` does, as its squash merge,
so that each version carries `-pr.<number>` exactly as the plan gives it. A
job that does so checks out the whole history, as the jobs of the Rust check
and of the builds do. `--plan <file>` stays for a call on a computer that has
a printed plan at hand.

## The entries of the checks

`declare` hands on, as its output `entries`, one matrix for the jobs of the
checks, and as its output `builds` one for the jobs of the builds, and
`nebensound-repo job <entry>` runs one entry of either. Each job is the
same call with its entry, as one object of JSON; what the job has to do, the
tool works out from the repository at the commit of the run, and only passed or
failed crosses from one job to another. The workflow hands the entry on as the
job's whole matrix, `toJSON(matrix)`, through a variable of the step and never
written into its script, and names no check and no build: a check or a build
added to the register and the tool changes no workflow file.

The register says on which side each check is (`kind`, see
[the register](register.md#checks)): a reading check runs only programs of the
pipeline on the repository's files, an executing check runs code of the
repository. The entries are, in this order:

| Entry                                                                                                                            | What it runs                                                                                                                                                                                                                                                                     | `fetch-depth`                                                                         | Cache            |
| -------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ---------------- |
| `{"entry": "reading", "job": "Check files", …}`, always                                                                          | Every reading check in every unit the plan starts it at, and what the run asks for and nobody has written yet: every check, build, version writer and publish target the tool does not carry out, and every unit after the first that publishes to `pages`, each failed by name. | `1`                                                                                   | none             |
| `{"entry": "check", "check": "<check>", "unit": "<path>", "job": "Check <check> (<unit>)", …}`, one per executing check and unit | That check in that unit.                                                                                                                                                                                                                                                         | `0` for a check that writes the versions before it tests a package (`rust`), else `1` | Cargo for `rust` |
| `{"entry": "xtask", "job": "Check xtask", …}`, where `xtask/Cargo.toml` exists                                                   | The repository's own checks, as `xtask` runs them.                                                                                                                                                                                                                               | `1`                                                                                   | Cargo            |

Every entry of the checks also names its runner (`runs-on`, `ubuntu-latest`).
The unit in the name of a job is `repository` or `component <name>`. An entry
without a cache has no key `cache`, so that the matrix holds no null.

The entries of the builds are one per unit that starts a build the tool
carries out and that the plan gives a version of this run, in the order of the
plan, and none in a run off `main`:

| Entry                                                                                                                                 | What it runs                                                                                                                                                       | `fetch-depth` | Cache |
| ------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------- | ----- |
| `{"entry": "build", "build": "<build>", "unit": "<path>", "job": "Build <unit>", …}`                                                  | The programs the register names for the build, set up; the versions written with each version writer the unit selects, as `write-versions` writes them; the build. | `0`           | none  |
| `{"entry": "build", "build": "<build>", "unit": "<path>", "target": "<target>", "job": "Build <unit> (<target>)", …}`, one per target | The same, for a build whose register entry lists targets, on the runner the register names beside the target.                                                      | `0`           | none  |

A build the tool does not carry out has no entry: the reading entry fails by
name for it, and no build starts after a job of the checks that failed. Each
step runs only after the one before passed, and the build names what it built
as the outputs `artifact` and `path` of the step, which a generic step uploads
(see [Running a build](#running-a-build)).

The call recomputes the plan, files alone or, for a build or an entry that
writes the versions, with the history and the pull request of the run (the
variables `NEBENSOUND_PULL_REQUEST`, `NEBENSOUND_TITLE` and `NEBENSOUND_BODY`),
and computes the entries of the checks or of the builds again. An entry that is not exactly one of them is refused before
anything runs, and the call prints the ones the plan holds. Then it sets up, in
their pinned versions as `setup --pinned --with-runtimes` does, the programs of
every reading check the plan starts, or those of the one executing check, and
runs the entry; the repository's own checks need none, since rustup provides
their toolchain. Programs and the tool's folder are found as the variables of
the run name them (`PATH`, and `HOME` for the cache directory).

The reading entry writes its log in one group per check, with every unit in
it, and then a table of check by unit, into the log and into the summary of the
run: `passed`, `failed`, `not written yet`, or `not run` when the programs
could not be set up, and an empty cell where the plan does not start the check.
What else is not written yet is a finding, and stands in the list of the
findings below the table. The entry has
the checkout and not the history, so a build that is not written yet fails it
whether or not its unit builds in this run, as a publish target does.

The cache of an entry that starts Cargo is data for a generic cache step of
GitHub's own action (`key`, `restore-keys` and `path`, one path per line), which
restores it before the call and saves it after a job that passed when nothing
was saved under its key yet. It holds what Cargo downloads
(`~/.cargo/registry/index/`, `~/.cargo/registry/cache/`, `~/.cargo/git/db/`)
and what the dependencies built in the folder Cargo builds the unit's workspace
into (`target/`, below the unit's path; for the xtask `target/` and
`xtask/target/`). The key names the entry and its runner, and
holds a digest of every `Cargo.toml`, `Cargo.lock`, `rust-toolchain`,
`rust-toolchain.toml`, `.cargo/config` and `.cargo/config.toml` Git tracks,
wherever they stand, and for a check what the register pins for it: its
programs with their versions and its coverage toolchain. `restore-keys` is the
key without the digest, so a change of the dependencies starts from the cache
before it. The key leaves out the exact build of the toolchain a channel such
as `stable` resolves to on the day, the runner's image and the sources of the
workspace: none of them decides whether an artifact may be used. Cargo does,
by the fingerprint it keeps beside every artifact (the compiler's version, the
profile, the features, the flags and the sources it was built from), and it
builds anew whatever does not match. So a cache restored under an older key
changes how long an entry takes, never what it finds.

In a run on GitHub Actions (`GITHUB_ACTIONS=true`) the call prunes the folders
Cargo builds into after the entry ran, before the cache step saves them, and
says in a group of the log what it took out: they keep only what the
dependencies the workspace's `Cargo.lock` takes from a registry or from Git
built, under the names Cargo gives their artifacts, taken from each name in
`build/`, `.fingerprint/` and `deps/` as it is or before its last `-` (the
layout of Cargo's newer build folder, which the coverage run uses, keeps a
package's artifacts in `build/<package>/`); in `deps/` also
under the name of a library the fingerprint of such a dependency names, where
it differs from the package's, such as `debug_unreachable` of
`new_debug_unreachable`. Everything the
workspace's own packages built goes, and so does every other file of a
profile: binaries, incremental state, documentation and the packages of the
package test. A folder that holds `CACHEDIR.TAG` or `.rustc_info.json`, such
as the one of the coverage run, is pruned the same way. Those artifacts change
with every commit, so they would only make the cache larger and slower to
restore and save. The lockfile is the nearest `Cargo.lock` above the folder,
up to the root of the repository; without one only what Cargo downloaded
stays. Elsewhere nothing saves a cache, and what Cargo built is left alone.

## Running a build

`build <build> <unit>` carries out one build of one unit the way the job of its
entry runs it (see [The entries of the checks](#the-entries-of-the-checks)),
after the version writers the unit selects: the builds `asciidoctor`,
`cargo-package`, `cargo-release`, `docker`, `esphome`, `node-red`,
`platformio`, `static` and `typst`. The unit has to be one the plan starts that
build for; a repository with errors builds nothing. As for `run`, the gate decides, and every call of `build` outside a workflow run
opens with the same line. A temporary folder a build makes lies in the folder
`RUNNER_TEMP` names, else in the system's temporary directory.

`build asciidoctor` builds a page of HTML for every AsciiDoc document of the
unit that no other document of the unit includes, with Asciidoctor.js, the
pinned copy in the tool's folder, on the Node.js found for it as `run` finds it
for the check `asciidoc`, and a PDF of each such document beside its page,
with Asciidoctor PDF, the pinned gems in the tool's folder, on the computer's
Ruby. Its version is the unit's version of the run,
resolved from the history as `plan` resolves it, for the pull request the
variables of the run name, or taken from `--plan <file>`. For a unit that
selects the version writer `asciidoc`, it expects that version already
written into the documents and holds every page to it (step 2): the job of
the entry runs the writers before the build, while `build` writes no version
itself, so outside a job `write-versions` comes first. Its steps, each in a
group of the log, up to the first that fails:

1. The documents of the unit: every file below the unit's path that the check
   `asciidoc` checks, as `files asciidoc` lists it, in path order, so a file an
   `[[exclude]]` takes out of the check is no document. Each is read as that
   check reads a file: a symbolic link, or a file behind one, is left out with
   a line in the log; a file that cannot be read, or that is not UTF-8, is a
   finding at it. A unit without a document fails, and so does one the plan
   gives no version of this run. The artifact is named
   `site-<path>@<version>@<sha>`, the path percent-encoded as for a crate and
   the commit `HEAD`.
2. The pages: Node.js started in the repository root, with its own folder in
   front of the `PATH`, on the script of the check `asciidoc`, handed the
   documents and a folder of the build. The script loads each document as the
   check does and converts it into a standalone page there, with `data-uri`
   set and `linkcss` and `webfonts` unset in a way the document cannot change,
   so that the stylesheet it names and the images it shows are embedded and
   Asciidoctor's default stylesheet loads no web fonts. The documents that
   become pages are the ones the check checks: every one no other includes
   whole, and of documents that include each other the first. A document
   Asciidoctor cannot load, and every message it logs for such a document,
   whatever its level, is a finding at the file and line the message names, or
   else at the document. For each such document the script also names whether
   Asciidoctor gave it a header with a title and the value of its attribute
   `revnumber` twice: once it was loaded, before it is converted, which is the
   version the header of its page shows, and once it was converted, which is
   the version the footer shows, after anything the body sets. When the unit
   selects the version writer `asciidoc`, the tool compares both values with
   the unit's version of the run: a document with such a header where either
   is another version, or none, is a finding at the document that names which
   place of the page would show which version, and the version of the run.
   Each page has its place in the folder `site` of the build: `index.html` for
   the one document of a unit that builds one, else the document's path from
   the unit's folder with `.html` in place of its extension, where one of them
   has to be `index.adoc` at the unit's root. Two documents that would become
   the same page fail the build.

   Before any page is placed, the pages are judged. The script names what a document
   asks for that a page can only load from the network, icons from a font
   (`:icons: font`) and formulas (`:stem:`); each fails the build at the
   document with what to do instead, and the page of such a document is
   judged once it asks for neither. Every other page is read with html5ever,
   as the page rules of the HTML check read one, and is a finding at its
   document for every script it runs and every address it would load by
   itself to be shown:
   - every `<script>`, in HTML and in SVG, with an address or without, and
     every event-handler attribute, one whose name starts with `on`;
   - the `href` and every candidate of the `imagesrcset` of a `<link>` whose
     `rel` holds anything other than a link the reader follows (`alternate`,
     `author`, `bookmark`, `canonical`, `external`, `help`, `license`, `me`,
     `next`, `nofollow`, `noopener`, `noreferrer`, `opener`, `prev`, `search`,
     `tag`);
   - `src` of `<img>`, `<source>`, `<video>`, `<audio>`, `<track>`,
     `<iframe>`, `<frame>`, `<embed>` and `<input>`, `data` of `<object>`,
     `poster` of `<video>`, every candidate of a `srcset`, a `background`
     attribute, and `href` or `xlink:href` of the SVG elements `image`, `use`
     and `feImage`;
   - in a `<style>` element and a `style` attribute, every `url()` and every
     `@import` of a string, found by a search that passes over comments and
     strings, where a line break ends a string, and leaves out the `url()` of
     an `@namespace`;
   - what the document of a frame's `srcdoc` would run or load, judged as a
     page of its own.

   An empty value, a fragment of the page (`#…`) and a `data:` address load
   nothing by an address, and a link the reader follows, `<a href>`, is not
   judged. Not judged:

   - what the search of the style does not see: it searches the style rather
     than parsing it, so a name written with an escape, such as `u\72l(`, and
     an address in a function other than `url()`, such as a string in
     `image-set()`, are missed;
   - an SVG presentation attribute with `url()`, such as `fill`, `stroke`,
     `filter`, `mask`, `clip-path` or `marker-start`;
   - what is embedded as `data:`, which is not opened: a stylesheet or an SVG
     image embedded that way may itself name an address;
   - `<meta http-equiv="refresh">`, which takes the reader elsewhere;
   - the `ping` attribute of a link;
   - a `javascript:` address of a link.

   Then each page is moved to its place in the folder `site`. The job, what
   Asciidoctor gives, the pages it writes and the folder `site` all lie in a
   folder of the work, inside the build's folder, so the pages of the
   documents that become none stay behind there.

3. The PDFs: Ruby started in the repository root, with its own folder in front
   of the `PATH`, the folders of the pinned gems in front of its load path
   (`-I`) and `RUBYOPT`, `RUBYLIB`, `GEM_HOME`, `GEM_PATH`, `GEM_SPEC_CACHE`
   and `RUBYGEMS_GEMDEPS` taken away, on a script of the tool,
   handed the documents that became pages and a folder of the build. Ruby
   starts with the features it would activate as gems before the script turned
   off, and the script first limits RubyGems to that Ruby's own gem folder (see
   [setting up the programs](#setting-up-the-programs)). The script
   loads each document from the folder it lies in, so that a relative path in
   `pdf-theme`, `pdf-themesdir` or `pdf-fontsdir` reads from there, in the
   safe mode `safe` with that folder as the base directory, with no
   extension, and with `allow-uri-read`, `source-highlighter` and `optimize`
   unset and `backend` set to `pdf` in a way the document cannot change, and
   writes its PDF into the folder of the build. A document Asciidoctor PDF cannot convert,
   such as one whose theme names a font that is not found, is a finding at it,
   and so is every message the converter logs for it, whatever its level, at
   the file and line the message names, or else at the document. When the
   unit selects the version writer `asciidoc`, each PDF is held to the version
   of the run as its page is, at the two points a PDF can show it: the value
   once the document is loaded, which a title page shows, drawn before the
   body for a book or a document that sets `title-page`, and the value once it
   is converted, which the running content of its pages shows where a theme
   fills the header or the footer with `revnumber`, drawn after the whole
   body. The finding names where the PDF would show which version, on a title
   page and in such running content. The script also names every file Ruby
   opened by its path while the document was loaded and converted, and
   whether it was
   opened to be written; every file it read that lies neither below the
   folder of the document nor in the pinned gems, each compared once every
   link in its path is followed, is a finding at the document, and so a theme,
   a font or an image above the folder of the document, or behind a link that
   leads out of it, fails the build. A file the converter wrote for the same
   document before it reads it, such as an image embedded in the document as
   data, is its own. The script also names every character that reached a
   font and was not drawn as itself, with the font's family, for a font from
   a file the file, and what the converter set in its place. It reads them
   where the converter replaces them and changes nothing of what is drawn. In
   a font every PDF reader carries, that is each character outside
   Windows-1252 that the converter turns into that character set, with `¬`
   in its place where the text came out with more `¬` than it holds, and
   else what the converter's own table gives for it. The converter does that
   before it breaks the text into lines and when it measures it, so a
   character it was handed is named even where the text is then cut off,
   such as running content longer than its line: the document holds it. In a
   font from a file, it is each character the text holds when it is drawn
   that the font has no glyph for. The tool decides which pass: a character
   that shows nothing or is a space, in whose place the converter set nothing
   or only what shows nothing or is a space, such as a thin space set as a
   plain space. Every other one is a finding at the document that names the
   character with its code point, the font and its file. Once every
   document is converted, the script names every gem RubyGems activated and
   what the tool needs to know of that Ruby, and a gem that is not part of
   that Ruby, or a specification in its gem folder that cannot be read, fails
   the build (see
   [setting up the programs](#setting-up-the-programs)). Each PDF then goes
   beside its page in the folder `site`, named as its document with `.pdf`
   in place of its extension: the one document of a unit gives `index.html`
   and `<name>.pdf`.
4. The site packed: the tool packs the folder `site` itself, with the `tar`
   library and no program, into one plain tar file, `artifact.tar`, in the
   build's folder, in the form GitHub Pages documents for a site. Its entries
   are everything below the folder at its path from there, without an entry
   for the folder itself: each folder before what it holds, and in a folder
   the names in the order of their bytes. Each is a file or a folder, in the
   ustar format, with the modification time 0, the owner and group 0 without
   names, and the mode `644` for a file and `755` for a folder, so the same
   pages give the same bytes. A file is read whatever links to it, so the tar
   holds no link; anything in the folder that is neither a file nor a folder,
   such as a symbolic link, fails the build by its path in the site, and so
   does a name the ustar format cannot hold. Its SHA-256 is printed. Then the
   folder of the work goes, with everything in it, so the tar is the one file
   the build's folder holds.

Then it names the artifact and the tar as the outputs `artifact` and `path` of
the step, for the step that uploads it with `actions/upload-artifact`. The tar
stays in the build's folder in the temporary directory.

`build cargo-package` builds the one Cargo package whose `Cargo.toml` stands at
the unit's path, with the programs on the `PATH` and in the unit's folder, in
these steps, each in a group of the log, up to the first that fails:

1. The toolchain the workspace pins, `rustup toolchain install` and
   `rustc --version`.
2. The package of the unit, from `cargo metadata --locked --no-deps`: the one
   whose manifest is the unit's own `Cargo.toml`. A unit without a
   `Cargo.toml`, or whose `Cargo.toml` is a workspace without a package of its
   own, fails. The artifact is named `crate-<path>@<version>@<sha>`, the path
   percent-encoded as jq's `@uri` writes it and the commit `HEAD`.
3. The local packages it reaches through its dependencies, from `cargo
metadata --locked --all-features`, each patched in from its folder for
   crates.io.
4. `cargo package --locked --allow-dirty --package <name>` with those patches,
   and the SHA-256 of the `.crate` printed.
5. The `.crate` unpacked into a temporary folder outside the source tree and
   tested there with `cargo +<toolchain> test --all-features` and the same
   patches, the toolchain being the one rustup names for the workspace. A
   failure names the two usual causes: a file the package leaves out, a
   dev-dependency without a version.

Then it names the artifact and the file as the outputs `artifact` and `path`
of the step, for the step that uploads it with `actions/upload-artifact`.

rustup, rustc and Cargo start under
[the rule for the Rust toolchain](#starting-the-rust-toolchain).

`build cargo-release` builds the one binary of the Cargo package whose
`Cargo.toml` stands at the unit's path, for one target, with the programs on
the `PATH` and in the unit's folder. The register lists the targets of the
build, each with the runner it is built on (see
[Builds](register.md#builds)), and `declare` gives each target a job of its
own on that runner. The tool builds for the one target whose processor and
operating system are those of the machine it runs on: the first part of the
target's name, and Linux for a target with `linux` in its name or macOS for
one that ends in `-apple-darwin`. Only a machine of the target's platform can
start the binary it built. The register holds that rule when it is read: it
refuses a target of any other platform, two targets of one platform, targets
on a build that builds once, and `cargo-release` without targets. The version
is the unit's version of the run, resolved from the history as `plan` resolves
it, for the pull request the variables of the run name, or taken from
`--plan <file>`. Its steps,
each in a group of the log, up to the first that fails:

1. The target of this machine, named in the log; a machine the register lists
   no target for, or more than one, is refused by name. Then the toolchain
   the workspace pins, `rustup toolchain install`, the target added to it with
   `rustup target add <target>`, and `rustc --version`.
2. The binary of the unit, from `cargo metadata --locked --no-deps`: the one
   binary of the package whose manifest is the unit's own `Cargo.toml`. A unit
   without a `Cargo.toml` fails, and so does one whose `Cargo.toml` is a
   workspace without a package of its own, naming the packages in it that
   have a binary, and a package with no binary or with more than one, naming
   them. The plan has to give the unit a version of this run. The artifact is
   named `executable-<path>@<version>@<sha>@<target>`, the path
   percent-encoded as for a crate and the commit `HEAD`.
3. `cargo build --release --locked --target <target> --package <name> --bin
<binary>`, with the package's default features.
4. The binary started with `--version`, under the same rule as the toolchain,
   with what it prints on both outputs in the log: it has to end within 30
   seconds, with success, and print the version of the run as a word of its
   own, on a pull request with `-pr.<number>` behind it.
5. The archive `<binary>-<target>.tar.gz` beside the binary in Cargo's
   `target/<target>/release`, holding the binary (mode `755`) and the licence
   of the unit (mode `644`), each under its own name at the top. The licence is
   every file whose name starts with `LICENSE`, `LICENCE` or `COPYING`, in any
   case, in the first folder from the unit's own up to the repository root
   that holds one; without one the build fails. The same files give the same
   bytes: a tar archive in the ustar format, the binary first and then the
   licence in the order of its file names, each with the modification time 0
   and the owner and group 0 without names, compressed with gzip at the best
   level with neither a time, a file name nor an operating system in its
   header. Its SHA-256 is printed.

Then it names the artifact and the file as the outputs `artifact` and `path`
of the step, for the step that uploads it with `actions/upload-artifact`.

The target `x86_64-apple-darwin` is built on GitHub's Intel image of macOS.
GitHub ends its Intel images of macOS in 2027; what happens to the target then
is ruled when it comes.

`build docker` builds the image of the unit's `deploy/Dockerfile`, with the
build context at the repository root, and runs only on an `x86_64` Linux
machine with Docker and its Buildx on the `PATH` and a daemon it reaches: it
builds and starts images for `linux/amd64` on the machine itself and reads
the user of the container from the host's `/proc`. Its version is the unit's
version of the run, resolved from the history as `plan` resolves it, for the
pull request the variables of the run name, or taken from `--plan <file>`; the
title is the unit's name, for the repository itself the name
`GITHUB_REPOSITORY` gives, else that of its folder. Its steps, each in a group
of the log, up to the first that fails:

1. The image of the unit: `deploy/Dockerfile` below the unit's path, which has
   to be there, the version, which the plan has to give, and the commit
   `HEAD`. The artifact is named `container-<path>@<version>@<sha>`, the path
   percent-encoded as for a crate. A machine other than an `x86_64` Linux one
   is refused here by name.
2. A builder of its own: `docker version`, `docker buildx version`, and
   `docker buildx create --driver docker-container` with the BuildKit the
   register pins as the image `buildkit`, by its digest.
3. `docker buildx build` for `linux/amd64` with `--no-cache`,
   `--provenance=false` and `--sbom=false`, the labels
   `org.opencontainers.image.version`, `.revision`, `.source` (in a workflow
   run, from `GITHUB_SERVER_URL` and `GITHUB_REPOSITORY`) and `.title`, into an
   OCI layout, `image.tar` in a folder of the build.
4. The layout unpacked beside the tar and held to its digests: one image
   manifest in `index.json`, and the manifest, every layer and the
   configuration the files their SHA-256 names. The configuration has to be for
   `linux/amd64` and carry the version as its label. The manifest digest goes
   into the log and into the summary of the run.
5. A `HEALTHCHECK` in the configuration, else the image is not started.
6. `docker load` of the tar, and `docker image inspect` of what it loaded: its
   ID has to be the digest of the configuration or of the manifest.
7. A fresh volume (`docker volume create`) at every path the configuration
   declares with `VOLUME`, then `docker create` and `docker start` without
   anything else.
8. `docker inspect` of the container's state, once a second, until it is
   healthy, unhealthy or stopped, for at most five minutes; when it is not
   healthy, its log (`docker logs`) and what its last health check printed.
9. The real, effective and saved user ID of its first process, from
   `/proc/<pid>/status`, taken back into its user namespace through
   `/proc/<pid>/uid_map`; 0 fails.
10. Trivy, the pinned copy in the tool's folder or the one on the computer,
    `trivy image --input <layout>` with `--config ""`, `--ignorefile ""`, a
    cache folder of the build, `--scanners vuln`, `--severity HIGH,CRITICAL`,
    `--ignore-unfixed` and a JSON report; every vulnerability in the report is
    a finding on the Dockerfile.

Then it names the artifact and the file as the outputs `artifact` and `path`
of the step, for the step that uploads it with `actions/upload-artifact`.
Whatever happened, a last group
removes what the build started: the container, its volumes, the loaded image,
the builder, and every file of the build's folder but `image.tar`, which goes
as well when the build failed. Docker, its Buildx and Trivy start under
[the rule for Docker and Trivy](#starting-docker-and-trivy).

Trivy's database of vulnerabilities is not part of the tool or the register.
Trivy fetches it in every run into the build's cache folder, from where it
fetches it by default: the OCI artifact `trivy-db` from `mirror.gcr.io`, else
from `ghcr.io`, under the tag of the database schema it reads. It is checked
only as an OCI artifact is pulled, against the digests of the manifest the
registry serves for that tag at that moment; nothing pins it, and no signature
of it is checked. An image that holds Java archives makes Trivy fetch its Java
database, `trivy-java-db`, the same way.

`build static` publishes the files of the unit as they are, as a site, and
starts no program and no code of the repository. Its version is the unit's
version of the run, resolved from the history as `plan` resolves it, for the
pull request the variables of the run name, or taken from `--plan <file>`.
Its steps, each in a group of the log, up to the first that fails:

1. The files of the unit. A unit at the root of the repository fails by name:
   its site would hold every file of the repository, its declaration and its
   workflows among them. Otherwise every file below the unit's path that Git
   tracks is published, in path order, hidden files and folders included; an
   `[[exclude]]` entry concerns the checks and takes nothing out. Each file is
   held to be a regular file reached through no symbolic link, as a file of
   the repository is before it is read: a link, the file itself or a folder
   on its way, is a finding at the link, once for each link; anything else
   that is no regular file, such as the folder of a submodule, is a finding
   at the file, and so is a file that cannot be read, such as one the
   checkout does not hold. Of each file the first bytes are read: one that
   starts with `version https://git-lfs.github.com/spec/v1` is a pointer of
   Git LFS, which stands in a checkout that does not fetch the files Git LFS
   keeps, and is a finding at the file. Each file is named in the log with
   its place in the site: its path from the unit's folder, or its name for a
   unit that is one file. A unit the plan gives no version of this run fails.
   The artifact is named `site-<path>@<version>@<sha>`, as for
   `asciidoctor`, and the commit is `HEAD`.
2. The site packed: each file copied to its place in the folder `site` of a
   folder of the work, inside the build's folder, and the folder packed into
   `artifact.tar` the way `build asciidoctor` packs its pages, in the same
   form. Its SHA-256 is printed, and the folder of the work goes.

Then it names the artifact and the tar as the outputs `artifact` and `path` of
the step, for the step that uploads it with `actions/upload-artifact`. The tar
stays in the build's folder in the temporary directory.

`build platformio` compiles the firmware of the unit's PlatformIO project with
PlatformIO Core, the pinned copy in the tool's folder or the one on the
computer. The version of the run is resolved as for `build typst`. Its steps,
each in a group of the log, up to the first that fails:

1. The environments of the unit: `platformio project config` reads the unit's
   `platformio.ini`, with the files it includes. The build takes the
   environments `default_envs` names, and every one when it names none. A
   unit without the file, a project without an environment and a default
   environment the project does not define fail. The commit is `HEAD`. The
   artifact is named `firmware-<path>@<version>@<sha>`, the path
   percent-encoded as for a crate.
2. The firmware compiled: `platformio run` once per environment, every one
   even when another failed. An error of the compiler is a finding at its
   place, written once however many environments share it. Where PlatformIO
   or Git says that something the project names is not there, or not without
   signing in, the finding at `platformio.ini` quotes the line and says that
   the job holds no credential. Any other failure is a finding at
   `platformio.ini` that points to the log. What an environment left is moved
   out of the folder PlatformIO builds in before PlatformIO starts again,
   since it empties that folder when a script of the project wrote a source
   file.
3. The firmware found: `platformio project metadata` names the program of each
   environment, and the firmware is the file beside it that is written to a
   board: the first there is of `.uf2`, `.bin` and `.hex`. An environment
   without one, such as one of the platform `native`, fails by name. Each
   file is named `<unit>-<version>-<environment>` with its extension, after
   the component or, for the repository itself, the repository. That name has
   to be one GitHub keeps, as for the PDF of `build typst`. Where the metadata
   names more images for the flash (`extra.flash_images`), such as the
   bootloader and the partition table of an ESP32, a second file ending in
   `.factory.bin` holds the content of the flash from address 0: each image at
   its address, the `.bin` beside the program at `extra.application_offset`,
   and `0xff` in between. The log lists the images with their addresses. An
   image that cannot be read, an address that is missing, two images at the
   same place and an end beyond 64 MiB are findings at `platformio.ini`.
4. The archive: the firmware files at the top of one tar archive, compressed
   with gzip and written so that the same files give the same bytes. The
   SHA-256 of each file and of the archive is printed.

PlatformIO runs in the unit's folder with the `PATH` of the run, without the
variables of the computer whose names start with `PLATFORMIO_` or `PYTHON`
and without the ones the workflow hands the tool (`NEBENSOUND_*`). The build
sets the ones it needs: the folders PlatformIO fetches and compiles into, all
of them in the build's folder, so that nothing is written into the checkout;
the version, as `PLATFORMIO_BUILD_FLAGS` with the definition
`FIRMWARE_VERSION`, a string; `SOURCE_DATE_EPOCH` with the time of the commit;
`GIT_TERMINAL_PROMPT` with `0`; and the settings that turn off colours,
progress bars and the reports to PlatformIO.

Then it names the artifact and the archive as the outputs `artifact` and
`path` of the step, for the step that uploads it with
`actions/upload-artifact`. The archive stays in the build's folder in the
temporary directory.

`build node-red` packs the flow files of the unit and starts no program. The
version of the run is resolved as for `build typst`. Its steps, each in a group
of the log, up to the first that fails:

1. The flow files of the unit: every `flows.json` and `flows_<hostname>.json`
   below the unit's path that the check `node-red` checks, as `files node-red` lists it, in path order.
   One below the unit's path that an `[[exclude]]` takes out of the check is a
   finding at it, and a unit without one fails. The modules are the ones the
   files name: those of the nodes in use, which Node-RED writes into the
   property `modules` of the node `global-config`, and those a function node
   imports, in its property `libs`, less those of Node.js itself. Two files that name one module at two
   versions fail. The commit is `HEAD`. The artifact is named
   `flows-<path>@<version>@<sha>`, the path percent-encoded as for a crate.
2. The archive: `manifest.json` and the flow files, each under its path from
   the unit's folder, at the top of one tar archive, compressed with gzip and
   written so that the same commit gives the same bytes. It is named
   `<unit>-<version>.tar.gz`, after the component or, for the repository
   itself, the repository, a name that has to be one GitHub keeps, as for the
   PDF of `build typst`. Its SHA-256 is printed.

Then it names the artifact and the archive as the outputs `artifact` and
`path` of the step, for the step that uploads it with
`actions/upload-artifact`. The archive stays in the build's folder in the
temporary directory.

`build esphome` compiles the device configurations of the unit with ESPHome, in
containers of its official image, the one the register pins by its digest. It
needs Docker on Linux or macOS. The version of the run is resolved as for
`build typst`. Its steps, each in a group of the log, up
to the first that fails:

1. The configurations of the unit: every YAML file below the unit's path that
   the check `yaml` checks, as `files yaml` lists it, and that holds the key
   `esphome` at its top. One that an `[[exclude]]` takes out of the check is
   left out with a line in the log, and so is every other YAML file. One that
   holds `packages` or a merge key at its top and no `esphome`, and which
   no other YAML file of the unit names by its path, is a finding. A tracked
   `secrets.yaml` is one anywhere in the repository, and a unit without a configuration fails. The commit is
   `HEAD`. The artifact of a unit with a publish target is named
   `firmware-<path>@<version>@<sha>`, that of any other
   `compiled-<path>@<version>@<sha>`, the path percent-encoded as for a crate.
2. The sources laid out: a copy of every file Git tracks, in the build's folder,
   since ESPHome writes beside a configuration, and a configuration can name
   files outside its unit. A symbolic link is left out with a line in the log,
   and no `secrets.yaml` is copied. For a unit without a publish target, each
   `secrets.example.yaml` is copied to `secrets.yaml` beside it as well.
3. ESPHome fetched: `docker pull` of the image by its digest.
4. The configurations compiled: `esphome compile` in that copy, once per
   configuration, each in a container of its own that goes when it ends, every
   one even when another failed, with the version as the
   substitution `firmware_version`. Every error ESPHome or the compiler names
   is a finding at its place, written once however many configurations share
   it; an error in the source of a component stands at the component's file in
   the repository, where one file alone can be meant. An error that names no
   place is a finding at the configuration that points to the log. For a unit
   with a publish target the firmware of the configuration is read, each file
   named `<unit>-<version>-<configuration>` with its extension, after the
   component or, for the repository itself, the repository, a name that has to
   be one GitHub keeps, as for the PDF of `build typst`. The folder a
   configuration was compiled in is deleted before the next one.
5. The product: the firmware files at the top of one tar archive, compressed
   with gzip; or, for a unit without a publish target, `compiled.json`, which
   names the unit, its version, the commit and every configuration with the
   platform it was compiled for. The SHA-256 of each file is printed.

The container sees one folder of the computer, that of the build, at the same
path, and ESPHome runs as the user who owns it, not as root. It gets no variable
of the computer. The build sets the ones it needs: the home and the folders
ESPHome fetches and compiles into, all of them in the build's folder;
`SOURCE_DATE_EPOCH` with the time of the commit; `GIT_TERMINAL_PROMPT` with `0`;
and the settings that turn off colours and the reports of PlatformIO.

Then it names the artifact and the product as the outputs `artifact` and `path`
of the step, for the step that uploads it with `actions/upload-artifact`. The
product stays in the build's folder in the temporary directory.

`build typst` builds the PDF of the unit's one Typst document with the Typst
compiler, the pinned copy in the tool's folder or the one on the computer, as
`run` finds it for the check `typst`. Its version is the unit's version of the
run, resolved from the history as `plan` resolves it, for the pull request the
variables of the run name, or taken from `--plan <file>`. Its steps, each in a
group of the log, up to the first that fails:

1. The Typst files of the unit: every file below the unit's path that the
   check `typst` checks, as `files typst` lists it, in path order. A Typst
   file below the unit's path that an `[[exclude]]` takes out of the check as
   a whole is a finding at it: the build needs every Typst file of the unit to
   tell which one is the document. Each is read as that check reads a file: a
   symbolic link, or a file behind one, is left out with a line in the log; a
   file that cannot be read, or that is not UTF-8, is a finding at it. A unit
   without a Typst file fails, and so does one the plan gives no version of
   this run. The commit is `HEAD`, and the date of the document the time it
   was committed, its committer date (`git show --format=%ct`). The artifact is named
   `document-<path>@<version>@<sha>`, the path percent-encoded as for a crate.
2. The files compiled: Typst started in the repository root with the `PATH` of
   the run compiles every Typst file of the unit on its own, with the flags,
   the folder of fonts and packages and the proxy of the check `typst` (see
   [Running a check](#running-a-check)), and two more fixed flags:
   `--creation-timestamp` with the time of the commit, so the date Typst
   writes into the document, and the one `datetime.today()` gives, come from
   the commit and not from the clock, and `--deps` with `--deps-format json`,
   so that Typst names every file the compilation read. Each writes its PDF
   into a folder of the work. Every diagnostic, a warning as an error does,
   every request the proxy refused and an end that does not fit what Typst
   printed is a finding at the file, as in the check; a diagnostic in a part
   is reported once. Every file is compiled even when another failed.
3. The document handed on: the document is the one Typst file that no
   compilation of another file of the unit read, by `include`, `import` or
   `read`; every other file is a part of it. A unit with several such files
   fails and names them; a unit with none fails as well. The PDF of the
   document is moved into the build's folder as `<name>.pdf`, the name of the
   document's file with `.pdf` in place of `.typ`. That name has to be one the
   upload of an artifact takes as it is and GitHub keeps as the name of a
   release asset: ASCII letters, digits, `.`, `-` and `_`, and no dot at the
   start. A document with another name fails the build at the document. Its
   SHA-256 is printed. Then the folder of the
   work goes, with the PDFs of the parts and everything else Typst wrote, so
   the PDF is the one file the build's folder holds.

Then it names the artifact and the PDF as the outputs `artifact` and `path` of
the step, for the step that uploads it with `actions/upload-artifact`. The PDF
stays in the build's folder in the temporary directory.

## Starting the Rust toolchain

Wherever the tool starts the Rust toolchain (rustup, Cargo, rustc, rustfmt,
and with them what Cargo starts, and cargo-deny and cargo-llvm-cov, which
start Cargo), it does so under one rule, and one place in
the tool builds every such command: in [the Rust check](#the-rust-check), in
[the builds `cargo-package` and `cargo-release`](#running-a-build) and in
[`xtask`](#the-calls-of-a-workflow-run). Every such program runs without the
variables of the computer whose names start with `CARGO` or `RUST`, other than
`CARGO_HOME` and `RUSTUP_HOME`, which only say where Cargo and the toolchains
are: so no setting that comes as a variable changes what a check finds or what
a build hands on. A variable the tool sets itself for a call, such as the
toolchain it names in `RUSTUP_TOOLCHAIN`, is set after the others are taken
out. Settings that come as files still apply, and the tool does not hunt them
down: a directory override rustup keeps in its settings file
(`rustup override set`), which ranks above `rust-toolchain.toml`, and Cargo's
configuration files in the folders above the workspace and in `CARGO_HOME`. A
hosted runner has neither, so they are ways a local result can differ from the
gate's, which is the one that counts.

## Starting Docker and Trivy

The image build starts Docker, its Buildx and Trivy under one rule, the same
kind as the one for the Rust toolchain: every such program runs without the
variables of the computer whose names start with `DOCKER_`, `BUILDX_`,
`BUILDKIT_` or `TRIVY_`, and without `SOURCE_DATE_EPOCH`, which Buildx hands
the build. Kept are `DOCKER_HOST`, `DOCKER_CONTEXT`, `DOCKER_CONFIG`,
`DOCKER_CERT_PATH`, `DOCKER_TLS`, `DOCKER_TLS_VERIFY`, `DOCKER_API_VERSION` and
`BUILDX_CONFIG`, which only say where the daemon and the files of Docker and
Buildx are and how to reach the daemon; the build names the builder it starts,
so no builder chosen in Buildx's files is used. So no setting that comes as a
variable, such as `DOCKER_DEFAULT_PLATFORM`, `BUILDX_GIT_LABELS` or
`TRIVY_SKIP_DIRS`, changes what the build hands on or what the scan finds.
Settings that come as files still apply, and the tool does not hunt them down:
Docker's `config.json`, which can hand a build proxies, and the daemon's own
configuration. A hosted runner has neither, so they are ways a local result can
differ from the gate's, which is the one that counts.

## The files of a check

`files <check> <unit>` names the files a check checks: below the unit's path,
every file the register gives that check, less what an `[[exclude]]` entry
takes out. `run` takes its list from the same place and checks exactly those
files, so `.nebensound/repo.toml` is the only place where
a file is taken out of a check.

The pair has to be one the plan starts: `files rust .` in a repository whose
Rust code is a component of its own is refused, with exit code `1`, rather than
answered with a list nobody checks. So is a check the register does not know,
and so is a repository with errors, for the same reason it gets no plan.

Phase 0 also holds the tools' own ways of leaving a file out against the
declaration — `.prettierignore`, `include` and `exclude` in `taplo.toml`,
`ignores` of markdownlint-cli2, `exclude_path` of lychee, `ignore` of rustfmt,
`include`, `ignore` and `exclude` of Pyright, `omit` of coverage.py, `exclude`,
`extend-exclude`, `include`, `lint.exclude` and `format.exclude` of Ruff,
through its `extend` as well, a Python file's `# ruff: noqa`, `.stylelintignore`
and `ignoreFiles` of Stylelint — and fails on every file one of them takes out
that no `[[exclude]]` entry does (`unexcused-ignore`). The checks read none of
them except lychee's `exclude_path`, which `run markdown` and `run html` apply
themselves, matched against the path from the root as phase 0 matches it, and
rustfmt's `ignore`, which takes effect on a nightly toolchain, and Ruff's
`# ruff: noqa`, which the file holds itself; run by hand, the tools read them
all.

## Setting up the programs

The checks call external programs: formatters, linters, a link checker; the
image build calls a scanner. The register pins each of them to one version, with
a download per operating system and architecture and its digest, and names the
runtime a program written in JavaScript or Python needs, with the lowest version
of it the program runs on ([Programs](register.md#programs)). `setup`
gets a computer ready to run the checks of a repository:

```bash
nebensound-repo setup                  # use what the computer has, install what it lacks
nebensound-repo setup --pinned         # install the pinned version of every program
nebensound-repo setup --with-runtimes  # the same, and a missing runtime without asking
nebensound-repo setup --check          # change nothing; say what is missing or differs
nebensound-repo setup --pinned toml    # only the programs of the check toml
nebensound-repo setup --pinned docker  # only the programs of the build docker
```

It sets up the programs of the checks the plan starts, or of the checks and
builds it is named, as the register names them (a name that names a check and a
build, such as `typst`, sets up both); the call of a job of the checks or of
the builds sets up the programs of its own checks or build alone, so that it
installs only what those call: the job of a `docker` build sets up Trivy. It
reads the repository like
`plan` does, and a repository with errors gets nothing set up,
for the same reason it gets no plan. It does not read the history, though, like
`files` and `excluded-packages`: which checks the plan starts never depends on a
version, so a shallow clone or an error about a version does not keep anyone
from setting up the programs.

- **By default** it uses a program that is on the computer already, found on
  the `PATH`, and says where its version differs from the pinned one. It
  installs the pinned version of what is missing, and nothing that is present.
- **`--pinned`** installs the pinned version of every program into its own
  folder, whatever the computer has, and leaves the computer's programs alone.
  This is the mode the gate runs in: the call of a job sets up the programs of
  its entry as `setup --pinned --with-runtimes <check or build>` does.
- **`--check`** changes nothing. It lists every program, and every runtime the
  default mode would need, with where it was found, what is missing, and which
  version differs from the pinned one.

A download is refused unless it has the digest the register pins, and nothing
of it is used then. Downloads go through `curl`, which macOS, Linux and Windows
bring; a program on a runtime is installed by that runtime's installer: npm
with `--ignore-scripts`, or pip into a virtual environment of its own, taking
only wheels, so that no build code of a dependency runs. The installer gets the
program's companions with it, the packages the register pins beside it that
are no command (Stylelint's: the configurations the pipeline's default extends
and the syntax it reads SCSS with; Asciidoctor's: its library), each held
against its digest as well. The gems of a program on Ruby, Asciidoctor PDF and
every gem it depends on, have no installer: the tool unpacks the files of each
gem into a folder of its own, `gems/<name>-<version>`, and writes the folders
Ruby loads them from, each gem's `require_paths` as its description names
them, into `load-path.json`, last. Nothing of a gem runs while it is put in
place, and a gem whose description names a native extension is refused, since
the tool compiles nothing. Ruby itself has no build in the register: it comes
from the computer alone, on GitHub Actions from the runner image, and a
computer without it, or with one older than a program on it needs, cannot run
that program; `setup` says so and installs none.

What a Ruby carries is part of the runtime, as with Node.js: its standard
library, its default gems, such as `json`, and the gems bundled with it, such
as `bigdecimal` and `logger` from Ruby 3.4 and 4.0 on, which come compiled
with every Ruby and which Asciidoctor PDF and its gems load. Only what the
tool fetches, the gems the register names, is pinned by digest. Ruby starts
the converter without `RUBYOPT`, `RUBYLIB`, `GEM_HOME`, `GEM_PATH`,
`GEM_SPEC_CACHE` and `RUBYGEMS_GEMDEPS`, so no variable adds a folder to load
from or a folder of gems. RubyGems stays on, since the gems bundled with a
Ruby from 3.4 on are found only through it. Left alone, it would also search
the folders of gems that Ruby knows by itself: the user's
(`gem install --user-install`) and the one a distribution gives to
`gem install`, such as `/var/lib/gems` on Debian and Ubuntu or Homebrew's
`lib/ruby/gems`. A computer that has gems installed for other work keeps
them there, such as a runner image with a tool written in Ruby, which brings
newer versions of some of Ruby's own gems with it. A gem from there would be
loaded in two ways:

- for a `require` that neither the pinned gems nor that Ruby answer. Of the
  pinned gems' requires, three can reach such a gem: a `prawn-gmagick` is
  loaded when the converter starts and then reads the images, an `idn-ruby`
  is loaded with `addressable`, and a `text-hyphen` is loaded when a document
  or its theme asks for hyphenation (`hyphens`); without it, that is a
  message of the converter and fails the build. The other optional requires
  are kept off by what the tool holds: the source highlighters by
  `source-highlighter`, `rghost` by `optimize` and `open-uri-cached` by
  `allow-uri-read`.
- in place of a default or bundled gem of that Ruby, such as `json`,
  `logger` or `bigdecimal`, which the script and the converter load, when a
  newer version of it is installed: RubyGems activates the newest version it
  finds, not the one that came with Ruby.

So RubyGems is limited to that Ruby's own gems before anything is loaded,
as a setting of the runtime like the variables taken away. Ruby starts with
`--disable=did_you_mean,error_highlight,syntax_suggest`, the three features
it would otherwise activate as gems before the script runs, and the script
first limits RubyGems to that Ruby's own gem folder (`Gem.use_paths`): the
folder `gems/<ruby_version>` below its `rubylibprefix`, beside its own
library, not the one a distribution gives to `gem install`. RubyGems always
knows the default gems besides. A gem in the user's folder or in a
distribution's folder for installed gems is then not found, and the build
runs on Ruby's own gems on such a computer.

A Ruby without a distribution's patch, as one built with ruby-build or from
source, installs further gems into that very folder, so the limit does not
keep them out. Once the documents are converted, the script therefore names
every gem RubyGems activated, with its name, its version and the file of its
specification as RubyGems names it; the pinned gems are found on the load
path and are never among them. It also names what the tool needs to know of
that Ruby: its version, its folder of default specifications, its own gem
folder, the name and version of every specification in that folder, and the
list RubyGems keeps of the gems that became bundled
(`Gem::BUNDLED_GEMS::SINCE`), each with the version of Ruby in which it
became bundled. The tool judges each gem as follows, comparing the folder a
specification lies in only after following every link in it, and taking the
file of the specification as RubyGems names it:

- A default gem is part of the runtime when its specification lies in that
  Ruby's folder of default specifications. That folder holds exactly the
  versions the Ruby ships, and nothing installed later is written there, so
  a newer `json` installed anywhere is not part of it, and neither is a link
  to a default specification from another folder.
- A bundled gem is part of the runtime when all three hold: its
  specification lies in that Ruby's own gem folder; its name is on the list
  of gems that became bundled, from a version of Ruby no later than its own;
  and it is the only version of that name in that folder. Nothing in that
  folder records which version the Ruby shipped, so a second version beside
  the one it shipped fails, newer or older. A gem that was bundled from the
  start, such as `minitest`, is not on that list and fails by name; the
  pinned set loads none. A Ruby that keeps no such list, as one before 3.3
  does, has no bundled gem that passes; up to 3.3 the converter and the
  script load only default gems.
- A specification in that folder that cannot be read fails the build by
  name, since the tool then cannot tell which gems the folder holds.

Every other gem fails the build, with a finding that names the gem, its
version and the file of its specification, and says why it is not the
runtime's: it lies outside Ruby's own folders, it lies in Ruby's gem folder
but is not on the list of gems that became bundled, or it is one of several
versions there. One case passes that should not: a version installed in
place of the shipped one, with the shipped one removed, as `gem update`
followed by `gem cleanup` leaves it on such a Ruby, is the only version of
its name in the folder and cannot be told from the shipped one. A library
that Ruby finds in the folders of the site or of the vendor on its load path
is loaded without RubyGems and is not judged yet (#379).

A download that fails for a reason that can pass is tried again: four attempts
in all, with a pause of 2, 4 and 8 seconds before the second, third and fourth.
A reason that can pass is an HTTP status of the server's side (500 and above,
GitHub's 618 among them), 408 or 429, a timeout, a host that could not be
resolved, a connection that could not be made or broke off, and an empty or
partial answer. Any other status, a 404 above all, a refused certificate and an
address curl cannot read fail at once. The log names each further attempt with
the reason and the pause; when the fourth fails as well, the error says that the
download failed after four attempts and that running the job again may help.
The digest is held against the file once it has arrived whole: a file with
another digest is refused at once and not fetched again. An attempt whose
connection is not made within 30 seconds, or whose transfer stays below 1 kB per
second for 30 seconds, is given up as a timeout; the whole download has no limit
in time, since the archives differ much in size. The attempts, the pauses and
the limits are fixed in the tool, not options. This holds for every download of
the tool: a program, a runtime, a companion, and coverage.py for the Python
check.

A **runtime** (Node.js, Python) is needed only for the programs the run
installs on it or starts through it: a program that is to be installed, since
the runtime's installer puts it in place, and a pinned copy installed with npm,
whose command is a script that calls the runtime. A pinned copy installed with
pip starts with the Python of its own environment, and a program on the
computer that the default mode leaves as it is starts the way it was installed;
for neither of them does `setup` look for the runtime or ask for it.

A runtime is never installed unasked. One on the computer is used as it is,
whatever its version, as long as it prints one and can run the programs that
need it, in every mode. The search goes on past one that prints no version
(such as the Windows Store's `python3.exe` stand-in) and past one older than one
of those programs needs: the register names the lowest runtime version each
program on a runtime runs on, as its package states it. When none is left, the
runtime counts as missing, and `setup` says which version the computer has.
When one is missing, `setup` lists what it would install and asks for a yes or
no in a terminal; `--with-runtimes` installs it without asking. Without a
terminal nothing is asked, and without `--with-runtimes` nothing at all is
installed then: not the runtime, and not the programs that do not need one.

The exit code is `0` when every program, and every runtime they need, is there
afterwards, and `1` when one is missing, a download or an installation failed,
or the repository has errors. A version that differs from the pinned one is
said and stops nothing.

Not every program has a build for every platform: on Windows there is none of
`dockerfmt`, and on Windows on ARM none of `hadolint`, `lychee` and `trivy`.
There the default mode uses the computer's copy, which then has to be on the
`PATH`, and `--pinned` cannot install them: it says so for each and
exits with `1`, even when the computer has them.

### The folder

The pinned copies live in the tool's folder in the user's cache directory:

| Operating system | Folder                                                             |
| ---------------- | ------------------------------------------------------------------ |
| macOS            | `~/Library/Caches/nebensound-repo`                                 |
| Linux            | `$XDG_CACHE_HOME/nebensound-repo`, else `~/.cache/nebensound-repo` |
| Windows          | `%LOCALAPPDATA%\nebensound-repo`                                   |

Inside it, every program and runtime has a folder per version:
`programs/<name>/<version>/` and `runtimes/<name>/<version>/`. An installation
counts once its folder holds the file `.nebensound-installed`, which is written
last; a folder without it is installed again. `downloads/` holds a download
only while it is checked and unpacked.

Nothing outside the folder is changed: no `PATH`, no shell profile, no program
of the computer. To remove everything `setup` installed, delete the folder:

```bash
rm -rf ~/Library/Caches/nebensound-repo                      # macOS
rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/nebensound-repo"    # Linux
```

```powershell
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\nebensound-repo"   # Windows
```

Before the tool was called `nebensound-repo`, the folder was called
`nebensound`. Nothing reads that folder any more, and it can be deleted the
same way.

A program installed with pip keeps the Python it was installed with. When that
Python is gone, `setup` installs the program again. On Windows, where the
environment holds a launcher that starts that Python, `setup` reads which one
it is from the environment's `pyvenv.cfg`.

### For the other calls

A call that runs a check asks where a program is with
`nebensound_repo::setup::find::locate`: the pinned copy when it exists, else the
one on the computer, together with the runtime it runs on, found the same way. A
runtime on the computer that is too old for the program is not given.

## Running a check

`run` carries out the checks for AsciiDoc, C and C++, CSS, Dockerfiles, the
examples of an environment file, HTML, JSON, Markdown, Python, Rust, shell
scripts, TOML, Typst and YAML the way the
jobs of the checks run them, on any computer the programs run on:

```bash
nebensound-repo setup --pinned --with-runtimes   # once, or after a change of the register
nebensound-repo run markdown .                   # the Markdown check of the repository
```

The gate decides: what counts is the result of the run on GitHub Actions. A
run anywhere else comes as close to it as is sensible but can differ, so every
call of `run` outside a workflow run opens with a line that says so, also one
that ends in a refusal or an error before the check starts: `Not running in
GitHub Actions, so the result can differ from the gate's, which is the one that
counts.` A workflow run's log does not get that line.

It takes exactly the files `files` names for the check and the unit, and a
pair the plan does not start is refused, as there. A reading check opens a
file of the repository only through one function,
[`plain_file`](../src/repository.rs), the one the preparing job reads the
declaration with: it refuses a path that is a symbolic link, lies behind one,
or is no regular file. A file of the list it refuses is left out, with a line
`<file> is left out: <why>` in the log, and is no finding; a file the check
reads by name (`lychee.toml`, `.lycheeignore`, `.hadolint.yaml` or
`.hadolint.yml`, a linter's configuration the tool reads) fails the check with
a finding on it, and is never taken as absent. What a program writes into the
folder of what `run` hands the programs is read back through
[`src/run/written.rs`](../src/run/written.rs), by a name the tool fixes, and a
test holds that the sources of the reading checks and of the key of the Cargo
cache open a file no other way. That covers what the tool reads and hands on,
not what a program it starts opens by itself, which follows a link: lychee the
target of a local link with a fragment (`[x](out.md#heading)`), and whether the
target of a local link exists; actionlint the metadata of a local action and a
local reusable workflow, and `.github/actionlint.yaml`; `taplo lint` the schema
a TOML file names in its first line (`#:schema <address>`) and every `$ref` of
it; Taplo's formatter `taplo.toml`; dockerfmt `.editorconfig`; Asciidoctor
a file a document includes and an image it embeds
([#279](https://github.com/Nebensound/pipeline/issues/279)). lychee and `taplo lint` also
open a file that a checked file names by an absolute address (`file:///…`),
which needs no link ([#280](https://github.com/Nebensound/pipeline/issues/280)). A repository with
errors gets nothing checked. It starts the programs the register names for the check,
found as [for the other calls](#for-the-other-calls), with the flags that set
their own ignore mechanisms aside, at the repository root, where the
repository keeps their configuration. It installs nothing: a program that is
neither pinned nor on the computer fails the check and names `setup`, and the
parts of the check whose programs are there still run. Two programs are run
through their internals, so that the repository's rules are laid over the
pipeline's default ([The rules](#the-rules)): markdownlint, a library with no
command, and Stylelint, on Node.js. Of those two only the pinned copy is taken,
since only its internals are known, and the check fails with a pointer to
`setup --pinned` otherwise. Asciidoctor.js, a library with no command as well,
is called the same way, from the pinned copy alone, on Node.js: it loads each
document in the safe mode `safe` with the document's own folder as the base
directory and converts it in memory to HTML, with no extension, nothing
loaded on behalf of a document, and `allow-uri-read`, `source-highlighter`
and `backend` set in a way the document cannot change; a document that
another includes only in part is checked on its own as well
([`asciidoc`](../README.md#asciidoc)). markdownlint gets the files and, for each group of
files with the same rules, the configuration the tool reads ([The configuration
of a linter](#the-configuration-of-a-linter)), and reads nothing else. What the
tool judges itself starts no program: whether a JSON, JSONC or YAML file parses,
which a missing program never keeps from running, whether the Dependabot
configuration matches the schema compiled in, whether a file that names its
schema matches that one, resolved without the network ([the schema a file
names](../README.md#the-schema-a-file-names)), whether an HTML page carries
what a page must carry ([The page rules](#the-page-rules)), and whether the
example of an environment file holds to the core of its format ([The example of
an environment file](#the-example-of-an-environment-file)). Stylelint gets, for
each group of stylesheets with the same configuration, a configuration object
the tool built and looks for none ([Stylelint](#stylelint)); what the default
extends and the syntax for SCSS it gets by their place in the pinned install,
with an empty ignore file in place of `.stylelintignore`. The link check of the
HTML check resolves a link from the root of a site, such as `/login`, below an
empty folder, and a second configuration behind the one the tool writes
leaves out every address below it, written with the folder's path without
links. lychee, the link check of the Markdown and the HTML check, is the one
program that does not start at the repository root: it starts in the folder of
what `run` hands the programs, with the configuration the tool writes from the
repository's `lychee.toml` and `.lycheeignore` and the files as absolute
paths, so that it reads nothing of the repository's configuration itself. The
keys the tool carries over and the ones it refuses by name stand in
[`src/lychee_config.rs`](../src/lychee_config.rs). actionlint uses the
ShellCheck and pyflakes on the `PATH`, where there are any, and the output says
whether it found them. Hadolint gets the repository's `.hadolint.yaml` or
`.hadolint.yml` at the root, or an empty configuration, and none of the
`HADOLINT_*` variables of the computer; `run` reads the failure threshold from
what Hadolint prints with `--verbose` and judges every finding of its JSON
report against it. ShellCheck runs with `--norc` and none of the
`SHELLCHECK_*` variables of the computer, and shfmt with its style as flags, so
neither reads a configuration of the repository or of the computer
([`shell`](../README.md#shell)). Every directive of
ShellCheck in a script, of whatever kind, gives its reason behind a second `#`,
and the tool reads one at every `#` of a line without parsing the shell.
typstyle runs with `--check` alone and without `CLICOLOR` and
`CLICOLOR_FORCE`, and Typst with fixed flags, without any `TYPST_*` variable,
`SOURCE_DATE_EPOCH` or proxy setting of the computer, behind a proxy of the
tool's own that refuses every request, with no font of the computer and no
package ([`typst`](../README.md#typst)).

Every part of a check runs even when one before it failed, so one run reports
every finding; the Rust check, the Python check and the C and C++ check leave
out what needs a step that failed ([below](#the-rust-check),
[below](#the-python-check), [below](#the-c-and-c-check)). What the programs print stands in the output. A
finding names
its file, and its line and column where the program gives them: in a workflow
run (`GITHUB_ACTIONS=true` without a terminal) as an annotation, elsewhere as a
line such as `README.md:3: error: MD001/heading-increment …`. A finding that
fails nothing, such as a Stylelint warning, a Hadolint
finding below the failure threshold or dockerfmt's warning about a setting of `.editorconfig` it
cannot use, is a warning: `::warning` in a workflow run, `Dockerfile:3:1: warning: …` elsewhere.
In an annotation the file name and the message are escaped the way the runner reads
them, so a name holding `,` or `:` points at its file. Every annotation of the
tool, those of phase 0 included, writes its `file=` in the runner's own
escapes (`%25`, `%0D`, `%0A`, `%3A`, `%2C`), so a name with a line break
points at its file too. The runner cannot be handed three kinds of name as
they stand, and none of them starts a command: a name that starts with `=`
(the runner drops the `=`, so the annotation sits on the name without it), a name
that ends in white space when `file=` comes last (the runner trims it), and
a name with a control character it has no escape for, which the tool writes
as `\t` or `\u{1b}`, as the report shows it (the annotation sits on no file).
The message of an annotation names the place as well: a finding of phase 0
behind its code, `[uncovered-file] at src/main.rs: …`, every other one at its
start, `src/drive.c:12:3: not covered by the tests: …`. The log of a run prints
an annotation without its properties, as `##[error]` and the message, and GitHub
shows at most ten error annotations per step, so the log is where a reader finds
the place of every finding, whatever their number, and so is the list in the
[summary of the run](#the-calls-of-a-workflow-run).

Only the tool writes workflow commands. In a workflow run everything else it
prints, what the programs print and every text from the repository, stands in
a stretch in which the runner processes no command: the tool writes
`::stop-commands::<token>` before it and `::<token>::` after it, with a token
of 16 random bytes from the operating system for each stretch, which no
program it starts is given and which the runner masks in the log. An
annotation waits until the tool writes its next other command, such as the
end of a group, or until the call ends, so that what a program printed stands
as one stretch and its findings follow it. No program's own annotation is
passed through: the script it runs for Stylelint hands
its findings over as data, one JSON object per line of a file, which the tool
writes; the script for markdownlint writes what markdownlint's library returns,
which the tool reads and writes, a line such as
`README.md:3 error MD001/heading-increment …` and a finding on its line; the
script for Asciidoctor writes, for each document, what it included and every
message Asciidoctor logged, which the tool reads and turns into findings. This holds
for every call in a workflow run, so `plan`, `files` and the other calls that
print data print it inside such a stretch there too. Outside a workflow run
nothing is a command, and text goes out as it is. Prettier names
no position for a file it finds unformatted; there the finding names the file
alone. The check against a schema, the Dependabot configuration's and the one
a file names, gives the JSON path always, and the line and column of the value
where the parser marks it.

### The Rust check

`run rust` checks the Cargo workspace at the unit's path, and unlike the other
checks it runs code of the repository. It runs these steps in this order, each
in a group of the log (`::group::` in a workflow run, its name elsewhere), and
names every step that fails below its group as `<step>: failed`. Every step runs
even when one before it failed, so one run reports every finding; only the first
two end the check when they fail, since every later step needs the toolchain and
the packages, and the coverage needs its tools. Code that does not compile fails
every step that builds it, and each repeats the error. A test that fails also
fails the coverage, which then measures nothing, and may fail the package test.
From Rust 1.74 on, Clippy, the documentation and the release build run with
`--keep-going`, so that a package that fails keeps only the packages that depend
on it from being judged; an older Cargo refuses the option and starts no further
package once one has failed:

1. Install the toolchain the workspace pins: `rustup toolchain install` from its
   `rust-toolchain.toml`, with rustfmt and Clippy.
2. Find the packages: `cargo metadata --locked` with all features, each local
   package held against the packages `[[exclude]]` takes out as a whole
   ([Excluded packages](#excluded-packages)). A member that is not out is
   checked; a path dependency that is no member and not out is formatted only;
   what is out is named with its reason and left out of every step.
3. Formatting: `cargo fmt --package` for the members, rustfmt for the other
   path dependencies, one call per edition, all with `--check` and
   `disable_all_formatting=false`. A file rustfmt names is a finding on it;
   the differences follow.
4. `todo!`, `unimplemented!` and `dbg!` stay errors: no attribute in a Rust
   file of a checked package and no configuration of Clippy lowers the lints
   for them, except the exemption of one item
   ([`todo!`, `unimplemented!` and `dbg!`](#todo-unimplemented-and-dbg)).
5. Dependencies: sources, licences and advisories, held to the policy of the
   defaults by cargo-deny as the register pins it
   ([Dependencies](#dependencies)). What this step refuses is still compiled by
   the later steps, its build scripts included.
6. Clippy with all features and with no default features, `--no-deps` and
   `-D warnings`, and with the lints for `todo!`, `unimplemented!` and `dbg!`
   as errors: `-D clippy::todo`, `-D clippy::unimplemented` and
   `-D clippy::dbg_macro`.
7. Tests with all features, the doc tests included, and with no default
   features, both with `--no-fail-fast`, so that a test program that fails keeps
   no other from running.
8. Documentation with `RUSTDOCFLAGS=-D warnings`.
9. A release build.
10. The oldest `rust-version` a checked package claims, compared as numbers,
    installed with the minimal profile, and the workspace built with it.
11. Coverage: the nightly toolchain the register pins for the check
    (`coverage-toolchain`), installed with `llvm-tools-preview`, and
    cargo-llvm-cov as the register pins it, found as for every other program,
    at 100% of regions, lines and functions. An excluded package's folder is
    left uncounted, or its own `.rs` files one by one where another package
    lies inside it. Installing the toolchain and finding cargo-llvm-cov is a
    step of its own, and where it fails, the coverage is left out.
12. The package test: the versions written as
    `write-versions --workspace <unit>` writes them, from the plan `--plan`
    names or, without it, resolved from the history; every published package
    that is checked packaged in one `cargo package`, each copied out of the
    workspace and tested there with its siblings' copies and the other local
    packages it reaches in place of crates.io, each even when one before it
    failed. Every `Cargo.toml` and
    `Cargo.lock` Git tracks is put back as it was, byte for byte, so a
    developer's working tree keeps what it held.

A workspace whose members are all excluded is only formatted. Every program
runs in the workspace's folder, under
[the rule for the Rust toolchain](#starting-the-rust-toolchain). What the
programs print stands in the output as it comes; the findings with a file are
the formatting's, those of the step for `todo!`, `unimplemented!` and `dbg!`,
which name the line as well, and those of the dependencies, on the
workspace's `Cargo.lock` or on the file they name.

#### `todo!`, `unimplemented!` and `dbg!`

A placeholder and a forgotten debug output do not pass the gate: Clippy reports
every call of `todo!`, `unimplemented!` and `dbg!` in a checked package, in
every target, tests included, as an error with its file and line. Clippy's
lints for them, `clippy::todo`, `clippy::unimplemented` and
`clippy::dbg_macro`, belong to its group `clippy::restriction`, which is off by
default; the check hands them over on the command line.

**One item is exempted** the way Rust offers it, with the reason expected:

```rust
#[expect(clippy::todo, reason = "the parser comes with the next change")]
fn parse(text: &str) -> Tree {
    todo!()
}
```

The attribute stands as it is written here, outside the item, on the item that
holds the call: a function, an impl, a `let` statement. The reason holds a
letter or a digit. Rust reports an expectation that nothing fulfils, so the
exemption goes when its call goes. On a module it covers the whole module.

**Nothing switches them off for a whole crate.** The command line wins over a
`[lints]` or `[workspace.lints]` table of the manifest and over an `-A` in
`RUSTFLAGS` or in the `rustflags` of Cargo's configuration, which is held by
cases of the check under `cases/check/rust/` (for what it does not win over,
see the end of this section).
An attribute in the source wins over the command line, and no form of the
command line gives both an error that a crate cannot lower and the exemption:
`-F` (forbid) refuses every attribute that names the lint, the exemption
included, and `--force-warn` passes over every attribute but only warns. So
the step before Clippy reads the tokens of every Rust file of the unit and fails
on every other attribute that lowers one of the three or the group
`clippy::restriction` below an error, each a finding on its line. A file
belongs to the package of the nearest `Cargo.toml` above it, and the step
leaves out only the files of a package the check does not check (an excluded
one, or a path dependency that is formatted only) and of a project Cargo does
not see. A file whose nearest `Cargo.toml` is that of the workspace alone, or
that has none above it, belongs to no package and is read, because a checked
package can pull it in with `#[path]` or a target `path`, and Clippy lints it
there:

| In the source                                                      | Result                                           |
| ------------------------------------------------------------------ | ------------------------------------------------ |
| `#[expect(clippy::todo, reason = "…")]` on the item                | the exemption: passes                            |
| `#[expect(clippy::todo)]`, or a reason without a letter or a digit | a finding: the exemption needs a reason          |
| `#![allow(clippy::todo)]`, `#![expect(…)]` at the crate root       | a finding: it covers the whole crate             |
| the same inside a module, `#[allow(clippy::todo)]` on any item     | a finding: `allow` and `warn` are no exemption   |
| `#[cfg_attr(test, allow(clippy::dbg_macro))]`, and `expect` in it  | a finding: the exemption is written as it stands |
| `#[allow(clippy::restriction)]`                                    | a finding: the group holds all three             |
| such an attribute inside a macro, or handed to one as its argument | a finding                                        |
| the same in a comment or a string                                  | nothing: it is no attribute                      |

Clippy's own configuration can switch `dbg!` off in every test:
`allow-dbg-in-tests = true` in a `clippy.toml` or `.clippy.toml`. Cargo's
configuration can point Clippy to such a file in any folder, so the step reads
every one the repository keeps, wherever it lies, and fails on that key at its
line. A Rust file that holds no tokens Rust can read is named and left to
Clippy, which reports it where it compiles it.

What the step does not see: it reads tokens and expands no macro, so code of
the repository that builds such an attribute by other means is for the review
of the change to see, as is a macro of the repository that expands to one of
the three, whose call Clippy does not report. Nor does the command line win
over everything in the repository's Cargo configuration: a `--cap-lints` in
its `rustflags` caps every lint, these and `-D warnings` alike, and a
`CLIPPY_ARGS` that its `[env]` table forces replaces what the check hands
Clippy ([#250](https://github.com/Nebensound/pipeline/issues/250)).

#### Dependencies

The dependencies of every Rust workspace are held to one policy, which the
defaults hold under `[rust-dependencies]`
([the register](register.md#rust-dependency-policy)) and no repository can
change:

- **Sources**: a package comes from crates.io. A git source fails, and so does
  a local package outside the repository, a dependency by path that cargo-deny
  would let pass: the tool finds it in what `cargo metadata` said and names it
  on the workspace's `Cargo.lock`. The repository's Cargo configuration cannot
  replace a source: a table `[source]` or the key `paths` in a `.cargo/config.toml`
  or `.cargo/config` in the workspace's folder or a folder above it up to the
  repository root, tracked by Git or not, fails by name on that file, since
  with either Cargo takes packages from elsewhere while `Cargo.lock` still
  names crates.io. The tool reads the file as data and starts nothing for it.
  Such a file the tool cannot read as a plain file of the repository fails by
  name on that file too, since Cargo would read it all the same: a link, a file
  behind a link (a folder `.cargo` that is one, which Git tracks as the link
  alone), or a file it may not read.
- **Licences**: a package stands under a licence the policy allows for the
  audience the repository declares; every other licence fails. That holds for
  every dependency, also one that only tests, examples or benchmarks use. The
  repository's own unpublished packages are not judged. The licences come in
  layers ([the register](register.md#rust-dependency-policy) says why): the
  base, the permissive licences, holds for every audience; the addition for
  `internal`, weak copyleft such as `MPL-2.0`, holds beside it only for a
  repository whose audience is `internal`; `public` and `customer` get the base
  alone, and so does a declaration that names no audience. A licence stands in
  a layer when a package of a repository of the organization needs it, whether
  that repository calls the pipeline yet or not; each stands in the defaults
  with its reason, and one without a reason fails the reading of the defaults.
  The layer follows the declared audience alone: the tool reads one audience,
  the repository's, and a unit carries none. It does not know whether the
  software of an `internal` repository is passed on; the register names the
  case this leaves open. Strong copyleft, source-available licences and
  special cases stand in no layer: a repository excepts a single package, with
  its reason, below.
- **Advisories**: a known vulnerability and a version its registry has yanked
  fail; an unmaintained or an unsound package is a warning, a direct
  dependency or not.
- Several versions of one package are no finding.

A repository adds exceptions only, each with a reason, in
`rust-dependencies.toml` at its root, the file the register names for
cargo-deny:

```toml
[[advisory]]
id     = "RUSTSEC-2021-0003"
reason = "the crate never calls insert_many"

[[license]]
package = "option-ext@0.2.0"  # or a name alone, for every version
allow   = ["MPL-2.0"]
reason  = "used unchanged, as a library"

[[clarify]]
package    = "ring"
expression = "MIT AND ISC AND OpenSSL"
files      = [{ path = "LICENSE", hash = 0xbd0eed23 }]
reason     = "its licence file holds three texts"
```

Each entry is an [exception](declaration.md#exceptions) to the policy and
holds to the rules every exception holds to. The tool reads the file key by key
([`src/rust_dependencies.rs`](../src/rust_dependencies.rs)) and writes the
configuration cargo-deny gets itself; phase 0 lists each entry with its reason
among the exceptions. An exception without a reason, a key that would change
the policy (such as `licenses`, `sources` or `advisories`, cargo-deny's own
tables), and a key it does not know fail the step by name. A yanked version
cannot be excepted, and neither can a source. An exception that excepts nothing
for the unit the check runs at is a warning on `rust-dependencies.toml` that
names the unit: an advisory ignored that no package of the unit carries and an
exception to a licence that no package of it needs, as cargo-deny reports them,
and a clarification of a package that the unit's `Cargo.lock` does not hold,
which the tool finds itself, reading the package as cargo-deny does (`name`,
`name@version`, `name:requirement`). The file serves every unit that runs the
Rust check, and the job of one unit knows only its own, so the warning says to
remove the entry if no other unit that runs the Rust check needs it.

cargo-deny reads its configuration and its exceptions to licences by itself
from `deny.toml`, `.deny.toml`, `.cargo/deny.toml` and `.config/deny.toml`, and
from `deny.exceptions.toml` and the same three forms of it, in the folder of
the workspace and in every folder above it, also when it is handed a
configuration. The tool reads none of them: each in the workspace's folder or a
folder above it, up to the repository root, fails the step before cargo-deny
starts, and phase 0 names each one Git tracks that no `[[exclude]]` entry takes
out, wherever it lies (`unread-configuration`). Such a file in a folder above the repository is a way
a run on a developer's computer can differ from the gate's.

Then cargo-deny runs, with the workspace's members an `[[exclude]]` entry takes
out left out, with all features and `--locked`, on the checks of advisories,
licences and sources, the severity of each kind of advisory set on the command
line, and its findings as JSON. A member that is out is left out by its package
ID, which names its folder, never by its name alone: cargo-deny takes every
package an exclusion matches out of the whole graph, so a name would hide a
package of crates.io that shares it, with its advisories and its licence. Each
finding is one of the tool's, on the
workspace's `Cargo.lock`, with the package, its version, the advisory or the
licence, and the way out: raise or replace the package, or except it in
`rust-dependencies.toml` with a reason.

**The day counts.** cargo-deny fetches the advisory database,
`rustsec/advisory-db` on GitHub, in every run, into `CARGO_HOME`, without a
credential: it is public, the check's job holds only the token that reads the
repository and no secret, its checkout leaves the token behind nowhere, and the
step that starts cargo-deny is handed neither. It reads the index of crates.io
as well, to see whether a version is yanked. A run that cannot fetch the
database or read the index fails by name and never passes unchecked. So the
result depends on the day: a pull request can fail for an advisory published
since its last run, without a change of its own, as the image build can for a
vulnerability Trivy's database has learnt of. Nothing pins the database.

cargo-deny has no build for macOS on Intel. There a run uses the computer's
copy; without one, the step says with a warning that it did not check the
dependencies, and the check goes on. The gate checks them on Linux. `setup
--pinned` fails for cargo-deny there, as for every program without a build for
the computer.

### The Python check

`run python` checks the uv project at the unit's path, and like the Rust check
it runs code of the repository. It runs these steps in this order, each in a
group of the log, and names every step that fails below its group as `<step>:
failed`. Every step runs even when one before it failed, so one run reports
every finding; only the first two end the check when they fail, and the steps
from Pyright on need the project installed:

1. Find uv, Ruff, Pyright and coverage.py: the first three as the register
   pins them and `setup` finds them, as for every other check; coverage.py as
   the wheel the register pins, fetched into the check's folder and held to its
   digest, since it is laid over the project's environment and not started as a
   program of its own.
2. Install the project's Python: the `uv.lock` at the unit or the nearest folder
   above it, the `.python-version` at the unit or beside that lockfile, the
   interpreter it names installed with `uv python install`, which has to be one
   coverage.py runs on, and Ruff's configuration for the unit laid over the
   pipeline's default ([The rules](#the-rules)).
3. Install the project: `uv sync --locked`.
4. Formatting: `ruff format --check`, in the folder of Ruff's configuration,
   with exactly the files of the list and `--no-force-exclude`.
5. Ruff: `ruff check --no-fix` the same way.
6. Pyright in strict mode, with the repository's configuration laid over it,
   its `ignore` and `exclude` set aside and exactly the files of the list
   handed over by name; a lower mode in its configuration or in a file, and a
   `# type: ignore` without rules before a file's first statement, are
   findings of their own. Where Pyright analysed fewer files than it was
   handed, as it does with a file in a folder whose name starts with a dot,
   each file is run alone, and each one Pyright leaves out is a finding.
7. The tests: the project's pytest, run by coverage.py laid over the project's
   environment with `uv run --with`, measuring lines and branches below the
   unit; a test that fails is a finding on its file and line.
8. Coverage: every line and branch of every `.py` file of the list.
9. The wheel: `uv build --wheel` with the placeholder version `0.0.0`, written
   into `pyproject.toml` for the build and put back afterwards, installed with
   the locked runtime dependencies into a clean environment, where each
   command answers `--help` within 60 seconds and each package imports.

Python itself runs in three places, each because only the interpreter can
answer: whether pytest imports from the project's environment, whether a file
coverage.py did not measure holds a statement, as Python's own parser reads it,
and whether a package of the wheel imports.

uv keeps its cache, the interpreter, the links it would put on a `PATH`, the
project's environment and the clean one in the check's folder in the system's
temporary directory, which `run` removes again; it takes only a Python it
downloads itself, and prints no progress bars. Every program runs without
`PYTHONPATH`, `PYTHONHOME`, `PYTHONSTARTUP`, `VIRTUAL_ENV` and `CONDA_PREFIX`,
and with `PYTHONDONTWRITEBYTECODE=1`. Other settings still apply, and `run`
does not hunt them down: the variables of uv it does not set, such as an index,
and uv's configuration files in the user's folders. A hosted runner has none,
so they are ways a local result can differ from the gate's.

### The C and C++ check

`run cpp` checks the C and C++ files of the unit and builds and runs its tests
with CMake and CTest, and like the Rust and the Python check it runs code of
the repository. It runs these steps in this order, each in a group of the log,
and names every step that fails below its group as `<step>: failed`. Every
step runs even when one before it failed; a unit without a `CMakeLists.txt`
that Git tracks ends the check after the formatting, a build that fails ends
it before the tests, and a unit that registers no test before the tests run:

1. Find clang-format, CMake and Ninja as the register pins them and `setup`
   finds them, CTest beside CMake, `clang` and `clang++` on the `PATH`, and
   `llvm-profdata` and `llvm-cov` in the folder that Clang lies in, as Clang
   names it when it prints its version (`InstalledDir`, the folder of its own
   program with links followed, also where the `clang` on the `PATH` is a
   stand-in that starts it, as on macOS); each of them prints its version. A
   Clang that names no such folder, or one without `llvm-profdata` or
   `llvm-cov` there, fails the step: another version elsewhere on the `PATH` is
   never taken, since it may not read what this Clang wrote. Where that folder
   holds an `llvm-symbolizer`, the tests get it as `ASAN_SYMBOLIZER_PATH`, so
   that AddressSanitizer names the file and line of each frame.
2. Formatting: `.clang-format` read as data
   ([the configuration of a linter](#the-configuration-of-a-linter)) and
   written into the check's folder, and every file of the list handed to
   clang-format on its standard input with `--style=file:<that file>` (or
   `--style=LLVM` without one) and `--assume-filename=<path>`, started in the
   check's folder outside the repository, so that it finds no
   `.clang-format-ignore` from the name it assumes upwards; what clang-format
   writes is held against the file, the first difference counted in
   characters. The allowances of the stretches switched off are read here and
   listed by phase 0 among the exceptions.
3. The build: `cmake -S <unit> -B <check's folder>/build -G Ninja` with
   `CMAKE_MAKE_PROGRAM`, `CMAKE_C_COMPILER`, `CMAKE_CXX_COMPILER`,
   `CMAKE_BUILD_TYPE=Debug` and the flags in `CMAKE_C_FLAGS` and
   `CMAKE_CXX_FLAGS`: `-fsanitize=address,undefined -fno-sanitize-recover=all
-fno-omit-frame-pointer -fprofile-instr-generate -fcoverage-mapping
-funique-internal-linkage-names -mllvm -system-headers-coverage`, then `cmake --build`. An error of the compiler
   (`file:line[:column]: error:`) and of CMake (`CMake Error at file:line`) is a
   finding there; one outside the repository names its place in the message.
   A Clang that refuses `-system-headers-coverage` gets a finding of its own
   that says so.
4. The tests: `ctest --show-only=json-v1` lists them, and `ctest
--output-on-failure --output-junit=<file>` runs them with
   `LLVM_PROFILE_FILE` in the check's folder. The tool reads the JUnit report:
   each test that failed or did not run is a finding, at the place of
   UndefinedBehaviorSanitizer's `runtime error`, at the first frame of
   LeakSanitizer's report that lies in the repository, its summary
   (`7 byte(s) leaked in 1 allocation(s)`) as its words, or at the `SUMMARY`
   line of another sanitizer, where that is a file of the repository. A path
   such as `src/../include/a.h` is normalised first. The report of a test that
   passes is not read: with the flags the tool sets, a report ends the program
   it is in, so one in a test that passes comes from a program the test
   started on purpose to see it fail.
5. Coverage: the programs CTest starts that CMake built, each once and one by
   one: its own profiles merged with `llvm-profdata merge -sparse`, and
   `llvm-cov export` over that program alone; the tool adds the reports up
   place by place. One report of several programs would not count right:
   llvm-cov finds the counts of a function by its name and the shape of its
   code, so a helper no test ran would count as run where another program ran
   one of the same name and shape, a source built twice with different
   definitions would be read once, and a function of a header that one program
   calls and another only includes would be left out with the warning
   `functions have mismatched data`. That warning for a program read with its
   own profiles is a finding, since the coverage of the program is not known
   then. A profile belongs to the program that holds the build ID the profile
   names (`llvm-profdata show --binary-ids`), which the linker writes into a
   program on Linux where Clang asks for it, as the one of the runner image
   does. One that names no ID, as on macOS, or that of no program of the
   tests, as from a program a test started, counts for every program, in a
   second reading, and the log says how many do; so there a helper of the same
   name and shape in another program can still hide one that never ran. One
   gap stays within a program: a `static` function of a source that is linked
   into it twice with different definitions is read once. The tool reads the regions of every function the report names and
   counts each for the file it lies in: a region of code counts, an expansion
   and a gap do not; a line counts where a region covers it and is covered
   where a region that starts on it ran, or, where none starts on it, the
   innermost region around it; a function counts for the file its first region
   lies in, and the records of one function, such as a `static inline` one in
   a header that several programs include, are one function, covered when any
   of them ran. llvm-cov's summary of a file is not read, since it counts the
   code of a macro where the macro is expanded. A test started through another
   program, such as `cmake -E env` or a script, names no program CMake built,
   and code built only into a shared library is not measured; the findings say
   so. Each file of the list that falls
   short is a finding at its first region no test ran, and each source file of
   the list the report does not name a finding at the file.

The option `-system-headers-coverage` is no part of Clang's documented
interface (see [the principles](principles.md#what-does-not-hold-yet)).

The build and the tests run in the check's folder in the system's temporary
directory, which `run` removes again, and nothing is written into the
checkout. CMake, CTest and the programs they start run without `CC`, `CXX`,
`CFLAGS`, `CXXFLAGS`, `CPPFLAGS`, `LDFLAGS` and `LLVM_PROFILE_FILE`, without
the variables Clang reads itself (`CCC_OVERRIDE_OPTIONS`, `CPATH`,
`C_INCLUDE_PATH`, `CPLUS_INCLUDE_PATH`, `OBJC_INCLUDE_PATH`,
`OBJCPLUS_INCLUDE_PATH`, `MACOSX_DEPLOYMENT_TARGET`, `LIBRARY_PATH` and
`COMPILER_PATH`), without every variable whose name starts with `CMAKE_`,
`CTEST_`, `ASAN_`, `UBSAN_` or `LSAN_`, and without those a step of the
workflow hands the tool. Settings that come as files still apply, and `run`
does not hunt them down, such as CMake's package registry in the user's
folder. A hosted runner
has none, so they are ways a local result can differ from the gate's.

### The page rules

The HTML check reads its page rules off each file itself, with html5ever, the
HTML parser of the Servo project, linked into the tool: the file is parsed by
the HTML standard, its tokenizer and its tree construction, as a browser builds
the document, with scripting off, so that what a `<noscript>` holds is read as
markup. A page is a file that holds a doctype or an `<html>` written as a tag;
any other file is a fragment and passes. Every page has a `<title>` with text
in it (`page/title`; the `<title>` of an inline `<svg>` does not count), a
`<meta name="description">` whose content holds text (`page/description`, the
name in any case), exactly one `<h1>` (`page/one-h1`), and an `alt` attribute
on every `<img>`, which may be empty (`page/image-alt`). What a `<template>`
holds counts as part of the page. Every finding is an error and names the line
and column of the name in the start tag of the element it is about, counted in
characters; a finding about the whole page stands at the `<head>`, else at the
`<html>`, else at the first element written, else at line 1, and a missing
`<h1>` at the `<body>` where one is written. An element the standard adds
without a tag, such as the `<head>` of a page that writes none, has no place,
so no finding stands there. A file that is not UTF-8 is read with every byte
that is not replaced. Nothing switches a rule off but an `[[exclude]]` entry:
the tool reads no configuration for them and no comment in the page.

### The configuration of PlatformIO

The check `platformio` runs `platformio project config --lint` with the options
`--json-output` and `--project-dir` once per file, with the pinned copy in the
tool's folder or the one on the computer. PlatformIO ends with 0 whatever its
lint finds, so the check reads the result, a dictionary the way Python writes
it, and a call that ends otherwise or prints something else fails at the file.
An error stands at the file and the line PlatformIO names, which can be a file
of `extra_configs`, and a warning, which has no line, at `platformio.ini`.

PlatformIO is started in a folder of its own, since it reads a `platformio.ini`
of the folder it is started in before any command, and keeps its settings there.
It gets no variable of the computer whose name starts with `PLATFORMIO_` or
`PYTHON` and none a step of the workflow hands the tool, reports nothing to its
makers and does not look for a newer version of itself.

### The example of an environment file

The check `dotenv` covers the files named `.env.example`, `.env.sample` and
`.env.template`, in every folder, and is part of the base set, so a repository
declares nothing for it. The tool reads each file itself and starts no
program; it formats nothing and changes no file. The programs that read an
environment file (the shell, Docker, and the libraries of each programming
language) agree on a core and differ around it, and the check holds a file to
that core. A file passes when it is UTF-8 without a byte order mark, its last
line ends with a line break, and every line is one of these:

- empty;
- a comment, with `#` as its first character;
- an assignment `NAME=value`: the name is one word, without white space, a
  quote, `#` or a control character, and has the form of
  [R0017 (environment-variable-names)](https://github.com/Nebensound/coding-guidelines/blob/main/pages/items/R0017.md)
  of the organization's coding guidelines, uppercase letters, digits and
  underscores and no digit first, and no line before it assigns it; `=` follows
  the name directly; and the value is empty, or text without white space,
  quotes or `#`, or text in one pair of single or double quotes that closes at
  the end of the line. No value holds a control character, and a backslash
  stands only inside single quotes, where every reader takes it as it is.

Each of these is an error at its file, line and column: a line that is none of
the three, among them one that starts with white space and one whose text
before `=` is not one word; a name in another form, which cites
`R0017 (environment-variable-names)`; white space before or after `=`; `export`
in front; a value that opens a quote and does not close it on the line, or goes
on after the closing quote; a value with white space, `#` or a quote outside
quotes; a control character in a value; a backslash outside single quotes; a
name that an earlier line assigns already; a file that is not UTF-8, one that
starts with a byte order mark, and a last line without a line end. A file whose
lines end with CR LF gets one finding for it, at the first such line, and every
line is judged as if the CR were not there.

An older name in another form, one that others rely on, passes where it is
allowed by itself. The line directly above its assignment is a comment that
holds `nebensound:allow(R0017)` and the reason, an allowance as every
[exception](declaration.md#exceptions) of a place in a file is one, named after
the rule the line departs from. It cannot stand on the assignment's own line,
since a value takes no comment after it.

```sh
# nebensound:allow(R0017) an older client reads this name
databaseUrl=postgres://localhost/app
```

The allowance covers that one assignment, and every other rule of the line
still holds for it. Phase 0 lists every name allowed this way with its reason
among the exceptions, as
`.env.example:3: nebensound:allow(R0017) for the name "databaseUrl": <reason>`. An
allowance without a reason is the error `allowance-without-reason`, and the
name below it stays a finding; one above a line that is no assignment (text
before `=` that is not one word among them: only a word is held to R0017, so
only a word can the allowance let pass), above a name that has the form anyway,
or on the last line allows nothing and is an error as well.

The environment file itself, `.env`, is never committed. No check covers it,
so one Git tracks fails phase 0 as
[`language-without-check`](declaration.md#language-without-check), with a
finding that says so and names `.env.example` as the place for its variables
(see [Never committed](register.md#never-committed)).

### What it hands the programs, and its exit code

What `run` hands the programs (an empty ignore file, the list of files, the
configurations, the schemas with their own location) goes into a folder of its
own in the system's temporary directory, which it removes again. The exit code
is `0` when nothing was found, `1` when something was or a program is missing,
and `2` for a check `run` does not carry out.

## Excluded packages

Rust code is excluded by the package, never by the file: an `[[exclude]]` entry
that takes a `.rs` file out of a package without taking out the folder that
holds its `Cargo.toml` fails phase 0 (`partial-package-exclusion`), at the
entry's line and column in `.nebensound/repo.toml`. A package is a folder with a
`Cargo.toml` that has a `[package]` table, and a `.rs` file belongs to the
innermost one around it.

`excluded-packages` lists the packages taken out as a whole:

```json
[
  {
    "path": "vendor/parser",
    "reason": "a vendored copy, kept as upstream wrote it"
  }
]
```

Printed as one line, in path order. It names every such package of the
repository, inside a Rust unit or not, so that a path dependency outside the
workspace is listed as well. A repository with errors gets no list, only a
sentence and exit code `1`, for the same reason it gets no plan.

## The rules

Markdownlint, Stylelint and Ruff run with a default of
the pipeline, which their blocks lay a repository's own configuration over rule
by rule (see
[Linter rules](../README.md#linter-rules)). `check` shows, per check, every
file that is laid over the default and every rule it sets, with how the rule
stands to the default:

```text
Rules

  markdown                                              Markdownlint: the default, with these laid over it
      .markdownlint-cli2.jsonc                          laid over the default rule by rule; it names no rule
      .markdownlint-cli2.jsonc                          for `.github/**`: laid over the default and the rules above, rule by rule
          MD041                                         false (the pipeline's file does not name it; Markdownlint's own default holds)
```

A rule the repository sets to what the default already gives it is `the same
as the default`; any other one stands `over the default`, with the default's
value. A rule the pipeline's file does not name keeps what lies beneath that
file, which the tool does not compile in: Markdownlint's own default for the
rule, and for Stylelint what the file's `extends` sets.
The report says so (`the pipeline's file does not name it; Markdownlint's own
default holds`, ``…; what its `extends: stylelint-config-standard` sets
holds``). Markdownlint rules are matched by any of their names and tags, in any
case, so `line-length` stands over the default's `MD013`; a tag over rules the
default does not give one value says so. The default of Stylelint names no
rule of its own, only what it extends (`stylelint-config-standard`), so every
rule a repository sets for it is shown as one the pipeline's file does not
name.

Read are, for Markdownlint and Stylelint, the one file the Markdown and the
CSS check read ([The configuration of a linter](#the-configuration-of-a-linter)),
with each difference by pattern shown under it. Each check prints the same
lines for its linter before it lints, so what the report shows is what runs.
Every file of their configuration that is not read and every key that is not
handed over is shown at its file, with why. A file in JavaScript is named, not
read: phase 0 runs no code of the repository. What an `extends` names is named,
not read.

Stylelint is shown only where its check covers a file. The HTML check lays no
configuration over a default, so it is not shown.

Ruff is shown only where the python check covers a file, too. Read is, for
each unit the check runs at, the configuration the Python check lays over the
default: the first of `.ruff.toml`, `ruff.toml` and a `pyproject.toml` with a
`[tool.ruff]` table in the unit's folder or the nearest folder above it, and
every file its `extend` names, each shown beneath the one that names it:

```text
  python                                                Ruff: the default, with these laid over it
      pyproject.toml                                    laid over the default rule by rule
          D100                                          off by `lint.ignore` (the default's `ignore` does not name it; its `select` is ["ALL"])
          CPY001                                        on by `lint.extend-select` (over the default, whose `ignore` names it)
          T201                                          off in "scripts/*" by `lint.per-file-ignores` (the default names no such pattern)
```

Ruff's rules are no map from rule to value: `select`, `extend-select`,
`ignore`, `extend-ignore`, `per-file-ignores` and `extend-per-file-ignores`
name rules and prefixes of them (`D`, `PLR2`, `ALL`), which Ruff weighs by how
specific each one is. The report does not resolve a prefix into the rules it
stands for: each entry is shown as the file writes it, and compared with the
same entry of the default, so `D` is `on` or `off` as written, with whether the
default's `select` or `ignore` names `D` itself. An `extend-select` entry
switches back on what the default's `ignore` names under it, so the report
names those entries too: `ALL` names every entry of that `ignore`, and `E`
names `E111`, `E114` and `E117`. An entry names the codes it begins only where
Ruff's linter prefix ends, so `E` does not name `ERA001` and `PT` does not
name `PTH123`; `PL` names pylint's `PLC`, `PLE`, `PLR` and `PLW`. A `select`
is shown as one list, since it starts over: the `select` and `ignore` beneath it, the
default's `select = ["ALL"]` included, no longer hold. A `per-file-ignores`
starts over as well, and the report names the default's patterns that no
longer hold. The settings are read in the `lint` table, or at the top where
`lint` does not name one. An `extend` that leaves the repository or that Ruff
would expand (`~`, `$`) is named, not read.

## The configuration of a linter

A reading check starts no code of the repository, so a linter under this rule
never looks for its configuration itself: the tool reads it, in one place
([`src/linter_config.rs`](../src/linter_config.rs)), and hands the linter the
configuration it wrote. The rules report and phase 0 read through the same
place, so what the report shows is what runs. markdownlint, Prettier,
Stylelint and clang-format are the linters under the rule today
([the C and C++ check](#the-c-and-c-check) reads clang-format's); the link
check's lychee gets its
configuration from the tool the same way
([`src/lychee_config.rs`](../src/lychee_config.rs)). The others still find and
read the repository's configuration themselves
([what does not hold yet](principles.md#what-does-not-hold-yet)).

1. **A repository's file is optional.** Without one, the pipeline's default
   holds. With one, its rules are laid over the default's rule by rule, and the
   rules report shows every difference, a rule switched off or loosened as well
   ([The rules](#the-rules)).
2. **One file per linter, at the root of the repository**, under one of the
   names the register gives the program, in a format of data, so that an editor
   reads the same file ([the register](register.md#configuration-of-the-programs)).
   The tool reads the first of them that stands at the root. A difference for a
   folder or a unit is written in that file, as a pattern.
3. **The tool carries over only what it knows**: rules, options that are data,
   and differences by pattern. Everything else fails the check by name: a key it
   does not know, a key that names code or another file, and a file it does not
   read. Phase 0 names every file it does not read as well
   (`unread-configuration`): another of the names at the root, one in a folder
   below it, and one written in JavaScript, wherever it lies. A file an
   `[[exclude]]` entry takes out is not named.

A file of YAML may use anchors and aliases, but what its aliases expand to is
bounded. An alias expands to a copy of the value its anchor names, the text of
every scalar in it included, and an anchor may itself hold aliases. So a file
of a few lines with aliases of aliases ("billion laughs") would expand to any
number of values, and one long scalar named by many aliases to any amount of
text. The aliases of a file may expand to at most 100000 values and to at most
1000000 bytes of scalar text in total. Each scalar, list and mapping counts as
one value, a key as well, and an alias inside an anchor counts with everything
it expands to. A file whose aliases expand to more fails the check at the file
with one of these two findings, followed by the line and column of the alias
that passes the bound, and none of it is handed on:

- `aliases expand to more than 100000 values, which the tool does not read; write the values out instead of using aliases.`
- `aliases expand to more than 1000000 bytes of text, which the tool does not read; write the values out instead of using aliases.`

The tool counts while it reads, before it builds any value, so refusing such a
file takes as little time and memory as reading its text, and what the aliases
of a file that passes can add stays at some tens of megabytes. A configuration
that names a block of settings in a few places stays far below both bounds.
Every YAML file the tool reads is held to the same bounds
([`src/nesting.rs`](../src/nesting.rs)), the YAML check's files and the
Dependabot configuration as well.

For markdownlint the file is an options file of markdownlint-cli2
(`.markdownlint-cli2.jsonc` or `.markdownlint-cli2.yaml`), whose rules stand
under `config`, or a file of rules only (`.markdownlint.jsonc`, `.json`,
`.yaml` or `.yml`). The keys the tool carries over, sets aside and refuses by
name stand in
[`src/linter_config/markdownlint.rs`](../src/linter_config/markdownlint.rs):

- Carried over: `config`, `overrides`, `frontMatter` and `noInlineConfig`.
  Every key of the rules is a rule, an alias or a tag of the pinned
  markdownlint, in any case, or `default`. `frontMatter` is a pattern of
  JavaScript; one that JavaScript does not read fails the check at its file,
  and markdownlint skips the front matter it knows by default. Empty text is
  no pattern and leaves that default in place, as with markdownlint-cli2.
- Set aside, since the check decides them itself: `globs`, `ignores` and
  `gitignore` (the files are those `files` names, and phase 0 holds `ignores`
  against the declaration, see [Exclusions](../README.md#exclusions)),
  `noBanner`, `noProgress`, `showFound` and `$schema`.
- Refused by name: `customRules`, `markdownItPlugins`, `outputFormatters` and
  `modulePaths`, which name code, `fix`, which would write the files, and
  `extends` in the rules, which names another file.

A difference by pattern is an entry of `overrides`, as markdownlint-cli2 writes
it:

```jsonc
{
  "overrides": [
    {
      "filter": [".github/**"],
      "combine": "merge",
      "config": { "MD041": false },
    },
  ],
}
```

`filter` holds patterns over the path from the repository root, where `*` stops
at a `/`, `**` does not, a leading `!` takes a match back, and a leading `./`
names the root and is taken off; the first entry whose `filter` matches a file
counts for it. `merge` lays its rules over the file's own, `replace` takes
their place; the pipeline's default lies beneath either way. markdownlint's
library knows no patterns, so the tool works out the rules of each file and
hands the files in groups of the same rules.

markdownlint reads the keys of the rules in order, and where two keys cover the
same rule, such as a tag and one of its rules, the later one counts. So the
tool keeps the keys in the order the file writes them, in JSONC as in YAML, and
hands them on in that order. It lays the layers as markdownlint-cli2 laid them,
with JavaScript's spread of one object over another: first the default's keys
in their order, then the file's, then those of the entry of `overrides` that
counts for the file (over the default alone for `replace`). A key that is
already there takes the new value in its place; a new key comes after the
others, in the order written. With `headings: false` and then `MD025: true`,
`MD025` holds; with `single-title: true` and then `headings: false`, it does
not.

### Prettier

Prettier formats in five checks: CSS, HTML, JSON, Markdown and YAML. Each of
them starts it through the same code (`Session::prettier` in
[`src/run.rs`](../src/run.rs)), which reads the repository's configuration
through [`src/linter_config/prettier.rs`](../src/linter_config/prettier.rs)
at the start of the check, so a configuration means the same in each, and a
problem with it fails each of them at its file. The pipeline has no default
style of its own: without a configuration, Prettier formats with its own
defaults, as before.

Prettier is started with `--no-config`: it looks for no file of its
configuration in any folder, reads no `.editorconfig`, and so loads no
configuration in JavaScript, no shared configuration and no plugin. It is
handed `--ignore-path` with an empty file, so it reads no `.prettierignore`
and no `.gitignore` either, and nothing else of the repository than the files
it formats. What it formats with, the tool works out for each file and hands
over as flags, one per option, such as `--tab-width=4`; Prettier is started
once for each group of files with the same options, which costs one more start
of Node.js (about 0.2 seconds) for each group beyond the first. The output
names the options of each group.

The tool reads two files at the root, in the order Prettier's documentation
gives them, each laid over the one before:

1. `.editorconfig`, read the way Prettier reads it: `indent_style`,
   `indent_size` and `tab_width` give `useTabs` and `tabWidth`,
   `max_line_length` gives `printWidth` (`off` for no limit), `quote_type`
   gives `singleQuote` and `end_of_line` gives `endOfLine`. A section's
   pattern without a `/` matches a file of that name in any folder; one with a
   `/` matches from the root. Every other property is passed over: the file
   belongs to editors and other programs as well. A file with a line that is no
   section, property or comment, which Prettier would pass over whole, and a
   section with a pattern the tool does not read (one with a group, `(...)`),
   fail the check by name.
2. Prettier's own file, the first of `.prettierrc` (JSON or YAML),
   `.prettierrc.json` (plain JSON, as Prettier reads it: no comments, no
   trailing commas), `.prettierrc.yml`, `.prettierrc.yaml`,
   `.prettierrc.json5` and `.prettierrc.toml` at the root; then every entry of
   its `overrides` whose patterns match the file, in their order. A file of
   YAML with more than one document, at which Prettier stops, fails the check
   by name.

The keys the tool carries over and refuses stand in
[`src/linter_config/prettier.rs`](../src/linter_config/prettier.rs):

- Carried over: every option of the pinned Prettier that says how a file is
  written, from `arrowParens` to `vueIndentScriptAndStyle`, each checked for a
  value it takes; `parser`, where it names a parser the pinned Prettier brings
  itself; and `overrides`. `printWidth` also takes no limit, written as for
  `rangeEnd` in the table below. `$schema` is passed over.
- Accepted only at the value that changes nothing, and then not handed over:
  `requirePragma`, `checkIgnorePragma`, `rangeStart` and `rangeEnd`. Any other
  value would pass a file or a part of it unchecked and fails the check by
  name. Prettier is started with these four set to that value anyway.
- Refused by name: `plugins` and `pluginSearchDirs`, which name code;
  `filepath`, which names another file; `cursorOffset`, which is for an
  editor. A file that holds text in place of options names a shared
  configuration, a module, and is refused whole.

`parser` says how Prettier reads a file, for example that files of one name
are JSON5 (`{ "files": "*.json", "options": { "parser": "json5" } }`). The
names it takes are the parsers Prettier brings itself, without a plugin:
`acorn`, `angular`, `babel`, `babel-flow`, `babel-ts`, `css`, `espree`, `flow`,
`glimmer`, `graphql`, `html`, `json`, `json-stringify`, `json5`, `jsonc`,
`less`, `lwc`, `markdown`, `mdx`, `meriyah`, `mjml`, `scss`, `typescript`,
`vue` and `yaml`. Any other name, such as `toml`, is one only a plugin would
bring, and fails the check by name. `parser` changes only how a file is read
that a check already formats, chosen by its name as the register gives it; it
brings no other file into a check. The list is taken from the pinned Prettier
itself: the choices of its option `parser` in its `index.mjs`, which its
`index.d.ts` gives as `BuiltInParserName`. A test holds the version the list
was read from to the version the register pins, so raising the pin fails the
tool's tests until the list is read again from the new version.

The value that changes nothing is the one Prettier takes when the key is not
written. JavaScript holds every number as a double, and so does the tool:

| Key                 | Value  | JSON    | JSON5                   | YAML                            | TOML          |
| ------------------- | ------ | ------- | ----------------------- | ------------------------------- | ------------- |
| `requirePragma`     | false  | `false` | `false`                 | `false`                         | `false`       |
| `checkIgnorePragma` | false  | `false` | `false`                 | `false`                         | `false`       |
| `rangeStart`        | 0      | `0`     | `0`                     | `0`                             | `0`           |
| `rangeEnd`          | no end | `1e999` | `Infinity`, `+Infinity` | `.inf`, `.Inf`, `.INF`, `+.inf` | `inf`, `+inf` |

JSON has no word for a number without an end; a number too large for a
double, such as `1e999`, is read as one, as JavaScript reads it, and JSON5 and
YAML read it the same way. TOML does not: the tool cannot read `1e999` in
`.prettierrc.toml` and names the whole file, so TOML writes `inf`. `0.0` and
`-0` are 0 as well. `null`, text such as `"false"` or `"Infinity"`, and any
other number take effect or are no value Prettier takes, and fail by name.

An entry of `overrides` is matched as Prettier matches it, over the path from
the root: a pattern of `files` without a `/` matches the file's name in any
folder, one with a `/` the whole path; `*` stops at a `/`, `**` does not;
`excludeFiles` takes files out of the entry. The forms of pattern that
Prettier's matcher, picomatch, can read differently from the tool's are not
read, and an entry that holds one fails by name:

- a group, `(...)`, with or without `*`, `?`, `+`, `@` or `!` before it, and a
  `|` anywhere, which parts alternatives there;
- a class such as `[[:digit:]]`; a class that starts with `!`, such as
  `[!_]`, in which picomatch reads the `!` as a character; a class of plain
  characters, such as `[ab]`, which picomatch also reads as its own text; and
  a class that does not start with `^` and holds a `/`, or a range whose ends
  enclose one, such as `[/-]` or `[.-0]`, which can match a `/` there;
- a sequence such as `{1..3}`; a pair of braces without a `,`, such as `{a}`,
  which picomatch reads as its own text; an empty alternative, as in `{,a}`;
  and an alternative that is a lone `*`, as in `{a,*}`, which can match the
  empty text, so that `web/**/{a,*}` matches `web`;
- a `+` right after a class or braces, `]+` or `}+`, which picomatch reads as a
  repetition, and a doubled plus, `++`;
- a run of three `*` or more; a `**` beside a brace or a `,`, as in `**{a,b}`
  or `{**,a}`, which crosses a `/` there; a pattern that ends in `**/`, which
  matches no file there; and an empty segment beside a `**`, `//**` or `**//`;
- a `!` after a leading `!` or `./`, as in `!!a` or `./!a`;
- a double quote, inside which picomatch reads every character as plain text,
  and a backslash.

Braces with a list, `{a,b}`, are read, and so are a class with a range or a
`^` that takes characters out, such as `[a-z]` or `[^_]`. Such a class never
matches a `/`, as in picomatch: `web[^_]x.css` does not match `web/x.css`.

```yaml
overrides:
  - files: "crates/*/tests/fixtures/**/*.json"
    options:
      tabWidth: 4
```

Not read, and named (`unread-configuration`): another of the names at the
root, one in a folder below it, a configuration in JavaScript or TypeScript
(`.prettierrc.js`, `prettier.config.mjs` and the others), wherever it lies,
and the `prettier` key of a `package.json` or `package.yaml`.

An `.editorconfig` in a folder below the root is not read either, and not
named: the pipeline's defaults take every `.editorconfig` out with an
`[[exclude]]` entry, and a file taken out appears in no finding. A repository
writes a difference for a folder into a section of the root's `.editorconfig`
instead, with a pattern that holds the folder:

```ini
[docs/**]
indent_size = 4
```

Otherwise the files below a folder with its own `.editorconfig` show as not
formatted, with no finding that names the cause: Prettier formats them
without what that file says, and a file written to it differs.

What a repository can make Prettier do is therefore what its options say:
how wide a line is, how a file is indented, which quotes and line endings it
has, which of its own parsers reads a file a check formats, and so on, per
file by pattern. It cannot make Prettier load or run anything, read another
file, read a file with a parser a plugin brings, or leave a file or a part of
it unchecked.

### Stylelint

The CSS check hands Stylelint, for each group of stylesheets with the same
configuration, a configuration object the tool built, and Stylelint looks for
no file of configuration: not the repository's, not one in a folder above it,
not one in a home folder. Nothing in that object comes from the repository but
rules and options that are data. What it extends and the syntax it reads SCSS
with come from the pipeline's default
([`rules/stylelint.yaml`](../rules/stylelint.yaml)) alone, by package: the
check hands Stylelint each of them by its absolute place in the pinned install,
resolved from the folder of the pinned packages and refused where it would lie
anywhere else, and Stylelint runs with that folder as its working directory.
So a `node_modules` folder the repository commits, holding a package of the
same name as a pinned one, is never loaded. Each stylesheet is handed over as
its content, with an empty ignore file in place of `.stylelintignore`, and
Stylelint's own leaving out of `node_modules` is switched off: nothing takes
out a file that `files` names.

The tool reads the first of `.stylelintrc` (YAML), `.stylelintrc.json` (plain
JSON, as Stylelint read it: no comments), `.stylelintrc.yaml` and
`.stylelintrc.yml` at the root. The keys the tool carries over, sets aside,
accepts only at `false` and refuses by name stand in
[`src/linter_config/stylelint.rs`](../src/linter_config/stylelint.rs):

- Carried over: `rules` and `overrides`, and the options that are data and fail
  nothing that would fail without them: `defaultSeverity` as `error`,
  `ignoreDisables`, `configurationComment`, `languageOptions` and the four
  `report…Disables`. Every key of `rules` is a rule of the pinned Stylelint
  18.0.0, or of stylelint-scss, the plugin the default brings along for
  `.scss`, written `scss/<name>`. The tool knows those names from lists
  compiled in, taken from the two packages (`lib/rules/index.mjs` and
  `src/rules/index.js`), and loads nothing to learn them; a key that is no
  such rule fails the check by name. The value of a rule is handed over as
  written: Stylelint checks its options and names a wrong one, and a rule may
  be switched off (`null`) or set to warn, as before.
- Set aside, since the check decides them itself: `ignoreFiles` and
  `allowEmptyInput` (the files are those `files` names, and phase 0 holds
  `ignoreFiles` against the declaration, see
  [Exclusions](../README.md#exclusions)), `cache`, `maxWarnings` (the check
  fails on every error and on no warning), `validate` (Stylelint checks the
  options of every rule) and `$schema`.
- Accepted only at `false`, the value Stylelint takes where the key is not
  written, and then not handed over: `fix`, which would fix what it can in
  memory and report only the rest, and `quiet`, which would drop every warning.
  Any other value, `true` among them, fails the check by name.
- Refused by name: `extends`, `plugins`, `customSyntax`, `processors`,
  `referenceFiles` and `formatter`, which name a module or another file, and
  `defaultSeverity: warning`, which would make every rule that names no
  severity of its own a warning and so switch the failing of the whole check
  off. Any other key fails by name as unknown.

A difference by pattern is an entry of `overrides` with `files` and `rules`,
and `name` for a label. `fix` and `quiet` are taken in an entry as at the top:
at `false` without a finding, at any other value failing by name. Any other key
in an entry fails by name, so a pattern can carry rules and nothing else. Every
entry whose `files` match a stylesheet counts for it, in their order, each laid
over the rules before it, as Stylelint 18.0.0 matches the patterns of a file at
the root: from the root of the repository, with `.`, `..` and a leading `./`
worked out as Node's `path.join` does. `*` stops at a `/` and `**` does not,
and a pattern that ends in `/**`, once or more, also matches the path before
them, unless that path ends in `*`. A pattern also matches the file's name
alone, so one without a `/` matches in any folder, and a pattern with a leading
`!` matches every path its pattern does not, so beside other patterns it takes
nothing back. Stylelint reads its patterns with picomatch too, and turns a
backslash into a `/`, so the forms that [Prettier](#prettier) does not read are
not read here either, also once the pattern is joined onto the root, and an
entry that holds one fails by name. So does a pattern that starts with `/`, or
whose `..` climbs above the root of the repository, with or without `!`:
Stylelint matches it against the full path of a stylesheet on the machine, so
what it matches would depend on where the repository lies. An empty pattern
fails by name too, since Stylelint would refuse the whole file at it.

```yaml
rules:
  color-hex-length: long
overrides:
  - files: ["legacy/**"]
    rules:
      color-named: null
```

The rules of a stylesheet are laid rule by rule, a later value in place of an
earlier one: the default, with its own entry for `.scss`, then the file's
rules, then each entry of its `overrides` that matches. A rule of the plugin
for SCSS (`scss/<name>`) counts only for a stylesheet the default reads as
SCSS, since only there it loads the plugin; for a `.css` file it is left out,
wherever it was written. Stylelint would report it there as an unknown rule,
even switched off.

Not read, and named (`unread-configuration`): another of the names at the
root, one in a folder below it, the same four forms in the folder `.config`
(`.config/stylelintrc`, `.config/stylelintrc.json` and the others), which
Stylelint would also find and which are named as files Stylelint would read by
itself, a configuration in JavaScript or TypeScript (`.stylelintrc.js`,
`stylelint.config.mjs` and the others), wherever it lies, and the `stylelint`
key of a `package.json`, wherever it lies. A YAML file with more than one
document, at which Stylelint stops, fails by name and hands nothing over.

What a repository can make Stylelint do is therefore: switch a rule of the
default off, set it to warn, set its options, or switch on a rule of the pinned
Stylelint, for the whole repository or by pattern, and the same for a rule of
its plugin for SCSS, which counts for the `.scss` files among them;
report its disable comments or ignore them; and teach the syntax checks what
its CSS knows beyond the standard. It cannot make Stylelint load or run
anything, read another file, leave a stylesheet out, or turn every rule into a
warning.

## Where the file list comes from

From `git ls-files`, not from a directory walk. What a repository holds is
decided by Git. A walk over the file system would count `target/`,
`node_modules/` and yesterday's half-finished file as well, and phase 0 would
judge things the repository does not have.

`git add` is enough; a commit is not needed, because `ls-files` reads the index.

The versions come from Git as well: the line of `main` (the first-parent line
of `HEAD`) and the declaration and the files each commit of that line held.
For a commit of the line that changes a `Cargo.toml` or a `Cargo.lock`, it
also reads every `Cargo.toml` that commit holds, as data and in one batch call
of Git, to find the Cargo workspaces edition 2 counts by.
The tags are read only to be held against that history: no version comes from
them. Where a unit lived is read at each commit from its own declaration, so a
unit that moves keeps its earlier releases, and a declaration written for an
edition this tool does not know stops the call, wherever it stands on the line.
A repository without a commit has no version yet; a shallow clone is an error,
because the history it lacks could hold the last release. Every option the person's Git configuration could change, such as
rename detection, is given on the command line, so the answer does not depend
on who runs it.

Unlike the file list, the versions need a commit. They are resolved for `HEAD`,
and each commit is read with the declaration it holds, so a change to
`.nebensound/repo.toml` that is not committed yet reaches them only in part; see
[what the history must hold](declaration.md#what-the-history-must-hold).

## What the output says

```text
Tree

  .                                                     [the repository]
    Cargo.lock                                          ✓ toml
    LICENSE                                             – **/LICENSE: legal text, taken as it is
    doc/                                                [component docs]
      handbook.typ                                      ✓ typst [component handbook]
    src/
      main.rs                                           × rust — nobody runs it here
          error[uncovered-file] at src/main.rs: …
```

| Mark | What it means                                                                                                                                                |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `✓`  | A check covers the file, and a unit containing it runs that check.                                                                                           |
| `×`  | A check **would** cover it, and no unit containing it runs that check. That is an error.                                                                     |
| `?`  | The register knows no check for this kind of file. Also an error — the gap belongs closed centrally, if need be with a check that fails until it is written. |
| `–`  | An entry takes it out, and behind it stands which one and why.                                                                                               |

In square brackets a unit stands **where it begins**, and not again at every
line below it. A finding hangs at the path it is about; what hangs at none — a
check without a find, an unreachable target, a path the repository does not have
— stands under `Findings`.

Between the tree and the findings stands `Exceptions`: every exception that
takes effect, with its reason, in one list (see
[Exceptions](declaration.md#exceptions)).

## The interface

The interface is a Cargo feature, `ui`, and it is **off by default**. The build
the composite action runs is the one without it: phase 0 in CI prints a
report and needs no terminal library, and this repository is the most trusted
code in the organization — it compiles nothing it does not call. In a build
without the feature `ui` is not a call at all; it is refused like any other
unknown word, with exit code `2`.

```bash
cargo run --features ui -- -C . ui            # on this repository
cargo run --features ui -- -C <directory> ui
```

`nebensound-repo ui` shows the same tree to walk through. The tree on the left,
on the right the same answer `explain` gives for the selected node — literally
the same one, so that two answers to one question do not have to be maintained.

| Key              | What it does                                           |
| ---------------- | ------------------------------------------------------ |
| `j` `k`, `↓` `↑` | select                                                 |
| `l` `→`, `Enter` | unfold                                                 |
| `h` `←`          | fold up; when nothing is open here, step out one level |
| `g`              | to the next gap, unfolding the way there               |
| `f`              | show only the gaps                                     |
| `?`              | the key list                                           |
| `q`, `Esc`       | quit                                                   |

On start the way to every gap is already open: what is missing should be visible
without looking for it.

The interface makes **no decision of its own**. It shows the same analysis, and
the exit code afterwards is the one `check` would have reported. Without a
terminal it does not start at all but says that `check` is the command for that;
otherwise it would write control codes into a log.

Where the output goes is passed in rather than asked for. Under `cargo test` the
standard output is the terminal the run was started from, so asking would be
answered truthfully — and a check of `ui` would take that terminal over.

## Developing

Every command runs at the root of the repository, where the toolchain is
declared.

```bash
cargo run --quiet -- -C . check    # phase 0 on this repository itself
cargo run --quiet -- -C . plan     # and the plan a run would start

cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings
cargo test --workspace --locked --all-features
cargo test --workspace --locked --all-features --doc
cargo test --workspace --locked --no-default-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked
cargo llvm-cov --workspace --all-features --locked \
  --fail-under-lines 100 --fail-under-regions 100 --fail-under-functions 100
cargo llvm-cov --workspace --no-default-features --locked \
  --fail-under-lines 100 --fail-under-regions 100 --fail-under-functions 100
```

Together these are the gate for the tool and the xtask: formatting, Clippy
with `-D warnings` in both builds, the tests in both builds, the doc tests,
rustdoc and full coverage of lines, regions and functions in both builds.
`--workspace` takes in both packages, as the Rust check of the repository does.

Raw mode, the alternate screen and the blocking read live in `src/terminal.rs`
and are checked from inside a **pseudo terminal** (`tests/pty.rs`) — the same
path a person takes. No line needs an exemption from coverage.
