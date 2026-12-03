//! The folder of what the programs are handed: the tool's own, made for one
//! run of a check, and what a program or a script of the tool wrote into it,
//! read back. It holds no file of the repository, and a file is read back by
//! its name in the folder alone, a name the tool fixes (`&'static str`), so no
//! path of the repository can reach a read here; a file of the repository is
//! read only through [`crate::repository::plain_file`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::Entry;

/// The folder of what the programs are handed, removed again when it is
/// dropped.
pub(super) struct Folder {
    /// The folder itself, which is removed with it.
    _dir: TempDir,
    /// Where it lies, without links: on macOS the temporary folder lies
    /// behind one, and lychee writes the addresses it resolves without it.
    path: PathBuf,
}

impl Folder {
    /// Makes the folder in `temp`, with the entries `entries` gives for its
    /// path in it: a file with its content, or a folder.
    pub(super) fn make(temp: &Path, entries: impl FnOnce(&Path) -> Vec<Entry>) -> io::Result<Self> {
        tempfile::Builder::new()
            .prefix("nebensound-repo-run-")
            .tempdir_in(temp)
            .and_then(|dir| fs::canonicalize(dir.path()).map(|path| (dir, path)))
            .and_then(|(dir, path)| {
                entries(&path)
                    .iter()
                    .try_for_each(|(name, content)| {
                        let at = path.join(name);
                        match content {
                            Some(content) => fs::write(at, content),
                            None => fs::create_dir(at),
                        }
                    })
                    .map(|()| Self { _dir: dir, path })
            })
    }

    /// Where the folder lies.
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// The file `name` in the folder, as text.
    pub(super) fn text(&self, name: &'static str) -> io::Result<String> {
        fs::read_to_string(self.path.join(name))
    }

    /// The file `name` in the folder, as bytes.
    pub(super) fn bytes(&self, name: &'static str) -> io::Result<Vec<u8>> {
        fs::read(self.path.join(name))
    }
}
