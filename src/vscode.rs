//! The files Visual Studio Code keeps in a folder `.vscode`.
//!
//! The editor reads them as JSON with comments, although their names end in
//! `.json`, and it and its extensions write them, with comments and in a
//! layout of their own. So the JSON check reads them that way and leaves their
//! layout alone, and no building block hands one to Prettier.

/// The names of the files, directly in the folder.
pub const FILES: [&str; 4] = [
    "extensions.json",
    "launch.json",
    "settings.json",
    "tasks.json",
];

/// Whether a file, by its path from the repository root, is one of [`FILES`]
/// directly in a folder `.vscode`, at the root or below it, since the editor
/// reads that folder in whichever folder it opens.
#[must_use]
pub fn is_file(file: &str) -> bool {
    let mut segments = file.rsplit('/');
    segments.next().is_some_and(|name| FILES.contains(&name)) && segments.next() == Some(".vscode")
}
