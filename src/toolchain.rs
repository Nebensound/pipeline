//! How the tool starts Cargo and the Rust toolchain: one rule for every such
//! start, in the Rust check (`run rust`), the build `cargo-package` and
//! `xtask` alike, and [`command`] the one place that builds those commands.
//!
//! Every program runs without the variables of this process that steer Cargo,
//! rustc and rustup ([`steers`]), so that no setting that comes as a variable
//! changes what a check finds or what a build hands on, and without those a
//! step of the workflow hands the tool itself (`NEBENSOUND_*`, such as the
//! pull request of the run, [`workflow::handed_in`]), as every program that
//! runs code of the repository, the Python check's as well. A variable a caller
//! sets on the command it gets, such as the toolchain it names in
//! `RUSTUP_TOOLCHAIN`, is set after the removals. Settings that come as files
//! still apply, and the tool does not hunt them down: a directory override
//! rustup keeps in its settings file, which ranks above `rust-toolchain.toml`,
//! and Cargo's configuration files in the folders above the workspace and in
//! `CARGO_HOME`. A hosted runner has neither, so they are ways a run on a
//! developer's computer can differ from the gate's, whose result is the one
//! that counts.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::workflow;

/// The variables that start like those that steer Cargo, rustc and rustup
/// and are kept all the same: they say where Cargo and the toolchains are,
/// not what they do.
pub const KEPT: &[&str] = &["CARGO_HOME", "RUSTUP_HOME"];

/// Whether a variable of this process steers Cargo, rustc, rustdoc or rustup,
/// or the tool itself, and is taken out of what the programs the tool starts
/// inherit: every one whose name starts with `CARGO` or `RUST`, such as
/// `RUSTFLAGS`, `CARGO_TARGET_DIR`, `RUSTUP_TOOLCHAIN` or
/// `CARGO_INCREMENTAL`, less [`KEPT`], and every one a step of the workflow
/// hands the tool ([`workflow::handed_in`]). Whoever starts the toolchain sets
/// what it needs itself.
#[must_use]
pub fn steers(name: &OsStr) -> bool {
    let text = name.to_string_lossy();
    ((text.starts_with("CARGO") || text.starts_with("RUST")) && !KEPT.contains(&text.as_ref()))
        || workflow::handed_in(name)
}

/// A command that starts `program` in the folder `dir`, with the search path
/// `search_path`, nothing on its input, and without the variables [`steers`]
/// names.
#[must_use]
pub fn command(program: impl AsRef<OsStr>, dir: &Path, search_path: &OsStr) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(dir)
        .env("PATH", search_path)
        .stdin(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if steers(&name) {
            command.env_remove(name);
        }
    }
    command
}
