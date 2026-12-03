//! What a program or a script of the tool wrote into the folder of what the
//! programs are handed, read back: a report, the findings a script hands
//! over. That folder is the tool's own, made for one run of a check
//! ([`super::Session`]), and holds no file of the repository; a file of the
//! repository is read only through [`crate::repository::plain_file`].

use std::io;
use std::path::Path;

/// The file at `path`, in the folder of what the programs are handed, as
/// bytes.
pub(super) fn bytes(path: &Path) -> io::Result<Vec<u8>> {
    std::fs::read(path)
}

/// The file at `path`, in the folder of what the programs are handed, as
/// text.
pub(super) fn text(path: &Path) -> io::Result<String> {
    std::fs::read_to_string(path)
}
