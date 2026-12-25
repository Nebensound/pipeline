//! The files Visual Studio Code keeps in a folder `.vscode`.
//!
//! The editor reads them as JSON with comments, although their names end in
//! `.json`, and it and its extensions write them with comments. So the JSON
//! check reads them that way, and formats them as every other file.
//!
//! `PlatformIO` is the exception. Whenever it sets up a project for the editor
//! or rebuilds the index of its code, it writes [`PLATFORMIO`] anew, in a
//! layout its templates fix and no setting changes. Prettier writes another
//! one, so a file formatted with it would fail again after the next time. In
//! the project of a unit that builds with `PlatformIO` these files are held to
//! its layout instead ([`is_of_platformio`], [`departs_from_platformio`]).

use crate::resolve::Unit;

/// The names of the files, directly in the folder.
pub const FILES: [&str; 4] = [
    "extensions.json",
    "launch.json",
    "settings.json",
    "tasks.json",
];

/// The names of those of [`FILES`] that `PlatformIO` writes.
pub const PLATFORMIO: [&str; 2] = ["extensions.json", "launch.json"];

/// The name of the build whose unit is a project of `PlatformIO`.
const BUILD: &str = "platformio";

/// Whether a file, by its path from the repository root, is one of [`FILES`]
/// directly in a folder `.vscode`, at the root or below it, since the editor
/// reads that folder in whichever folder it opens.
#[must_use]
pub fn is_file(file: &str) -> bool {
    in_folder(file).is_some_and(|(_, name)| FILES.contains(&name))
}

/// Whether a file, by its path from the repository root, is one of
/// [`PLATFORMIO`] in the folder `.vscode` of a unit that builds with
/// `PlatformIO`: there it writes them, beside the unit's `platformio.ini`.
#[must_use]
pub fn is_of_platformio(units: &[Unit], file: &str) -> bool {
    in_folder(file).is_some_and(|(folder, name)| {
        PLATFORMIO.contains(&name)
            && units.iter().any(|unit| {
                unit.path.to_string() == folder
                    && unit
                        .pipeline
                        .build
                        .as_ref()
                        .is_some_and(|build| build.as_str() == BUILD)
            })
    })
}

/// The folder that holds the `.vscode` a file lies directly in, as a unit's
/// path is written, and the file's name.
fn in_folder(file: &str) -> Option<(&str, &str)> {
    let (folder, name) = file.rsplit_once('/')?;
    match folder.rsplit_once('/') {
        Some((above, ".vscode")) => Some((above, name)),
        None if folder == ".vscode" => Some((".", name)),
        _ => None,
    }
}

/// The first line, from 1, on which a file that is JSON with comments departs
/// from the layout `PlatformIO` writes; [`None`] when it does not.
///
/// The layout: four spaces for each level, every entry of an object and of a
/// list on a line of its own, an empty one closed at once, and a line break at
/// the end. A comment takes a whole line and starts with `//`, wherever it
/// stands, and blank lines stand only before the value: `PlatformIO` writes no
/// others, and drops them when it writes the file anew. The order of the
/// entries is not judged.
#[must_use]
pub fn departs_from_platformio(text: &str) -> Option<usize> {
    let lines: Vec<(usize, &str)> = (1..)
        .zip(text.split('\n'))
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
        .skip_while(|(_, line)| line.is_empty())
        .collect();
    let value: Vec<&str> = lines.iter().map(|(_, line)| *line).collect();
    let expected = laid_out(&value.join("\n"));
    let mut expected = expected.split('\n');
    for (number, line) in &lines {
        if expected.next() != Some(line) {
            return Some(*number);
        }
    }
    // The file ends too early: the line break at its end is missing.
    expected.next().and(lines.last()).map(|(number, _)| *number)
}

/// A JSON value without comments in the layout of `PlatformIO`. Every string,
/// number and word stays as it is written. The slash of a comment is left out,
/// so that a text that holds one is never its own layout.
fn laid_out(value: &str) -> String {
    fn line(out: &mut String, depth: usize) {
        out.push('\n');
        out.push_str(&"    ".repeat(depth));
    }
    let mut out = String::new();
    let mut depth = 0_usize;
    let mut string = false;
    let mut escaped = false;
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        if string {
            out.push(character);
            string = escaped || character != '"';
            escaped = !escaped && character == '\\';
            continue;
        }
        match character {
            '{' | '[' => {
                out.push(character);
                while characters.next_if(|next| next.is_whitespace()).is_some() {}
                if let Some(close) = characters.next_if(|next| matches!(next, '}' | ']')) {
                    out.push(close);
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                line(&mut out, depth);
                out.push(character);
            }
            ',' => {
                out.push(character);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            '/' => {}
            _ if character.is_whitespace() => {}
            _ => {
                string = character == '"';
                out.push(character);
            }
        }
    }
    out.push('\n');
    out
}
