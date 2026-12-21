//! The questions `init` asks on a terminal, for each answer the call did not
//! give, and only where the file the answer goes into is to be written.
//!
//! Each answer goes through the parser of [`super::answers`] and the check of
//! [`Survey`] an argument goes through, so that a question and an argument
//! write the same files. An answer that does not read is asked again. An
//! empty answer takes the default where the question has one, and leaves the
//! marker otherwise. The end of the input leaves what is not answered yet as
//! if it had not been asked.

use std::io::{BufRead, Write};

use super::answers::{self, Answer, Answers, Licence};
use super::{CODEOWNERS, LICENCE, README, Survey};
use crate::audience::Visibility;
use crate::report::shown;

/// Where the questions go and the answers come from.
pub struct Terminal<'t> {
    /// What the person types, a line for each answer.
    pub input: &'t mut dyn BufRead,
    /// Where each question is written.
    pub output: &'t mut dyn Write,
}

/// The answers, with every question asked that applies.
#[must_use]
pub fn ask(survey: &Survey<'_>, mut answers: Answers, terminal: &mut Terminal<'_>) -> Answers {
    // `None` is the end of the input: what is left stays unasked.
    let _ = each(survey, &mut answers, terminal);
    answers
}

/// Asks the questions in turn, until the input ends.
fn each(survey: &Survey<'_>, answers: &mut Answers, terminal: &mut Terminal<'_>) -> Option<()> {
    if survey.drafts() {
        declaration(survey, answers, terminal)?;
    }
    if !answers.purpose.answered() && survey.writes(README.written).is_ok() {
        answers.purpose = question(
            terminal,
            "What is the repository for, in one line? (empty leaves a marker): ",
            None,
            answers::purpose,
        )?;
    }
    if !answers.owners.answered() && survey.writes(CODEOWNERS.written).is_ok() {
        answers.owners = question(
            terminal,
            "Who owns the repository? (@user or @organization/team, several separated by \
             spaces; empty leaves a marker): ",
            None,
            answers::owners,
        )?;
    }
    if !answers.licence.answered() && survey.writes(LICENCE.written).is_ok() {
        let default = survey.audience(answers).map(Licence::default_for);
        let prompt = default.map_or_else(
            || {
                "Which licence does LICENSE hold? (eupl-1.2, proprietary, open; empty leaves a \
                 marker): "
                    .to_owned()
            },
            |default| {
                format!(
                    "Which licence does LICENSE hold? (eupl-1.2, proprietary, open) [{default}]: "
                )
            },
        );
        answers.licence = question(
            terminal,
            &prompt,
            default.map(Licence::as_str),
            answers::licence,
        )?;
    }
    Some(())
}

/// The questions whose answers go into the declaration `init` drafts.
fn declaration(
    survey: &Survey<'_>,
    answers: &mut Answers,
    terminal: &mut Terminal<'_>,
) -> Option<()> {
    if !answers.audience.answered() && survey.visibility != Some(Visibility::Public) {
        let choices = if survey.visibility.is_some() {
            "internal, customer"
        } else {
            "public, internal, customer"
        };
        answers.audience = question(
            terminal,
            &format!("For whom is the repository meant? ({choices}; empty leaves a marker): "),
            None,
            |text| survey.audience_answer(text),
        )?;
    }
    if !answers.preset.answered() && survey.fits.len() > 1 {
        let names: Vec<&str> = survey.fits.iter().map(|fit| fit.name.as_str()).collect();
        answers.preset = question(
            terminal,
            &format!(
                "Which preset is written? ({}; empty writes the first and leaves a marker \
                 for each other): ",
                names.join(", ")
            ),
            None,
            |text| {
                let answer = survey.preset_answer(text)?;
                if answers.publish.given() == Some(&true) {
                    survey.check_publish(&answer, false)?;
                }
                Ok(answer)
            },
        )?;
    }
    if !answers.publish.answered()
        && let Some((name, targets)) = survey.publication(&answers.preset)
    {
        answers.publish = question(
            terminal,
            &format!(
                "Publish with the preset {name}, to {}? (yes, no) [no]: ",
                targets.join(", ")
            ),
            Some("no"),
            // Asked only where the preset written publishes, which is
            // what `--publish` is checked for.
            answers::publish,
        )?;
    }
    if !answers.components.answered() && !survey.packages.is_empty() {
        let paths: Vec<String> = survey
            .packages
            .iter()
            .map(|package| shown(&package.to_string()))
            .collect();
        answers.components = question(
            terminal,
            &format!(
                "Which packages are components? ({}, or none; several separated by spaces; \
                 empty leaves a marker): ",
                paths.join(", ")
            ),
            None,
            |text| survey.components_answer(text),
        )?;
    }
    Some(())
}

/// One question, asked until its answer reads; [`None`] once the input ends.
/// An empty answer stands for `default` where there is one.
///
/// Only the answer's type is generic here; the asking is [`asked`], one
/// function for every type, so that each of its ways is one piece of code.
fn question<T>(
    terminal: &mut Terminal<'_>,
    prompt: &str,
    default: Option<&str>,
    read: impl Fn(&str) -> Result<Answer<T>, answers::Refusal>,
) -> Option<Answer<T>> {
    let mut answer = None;
    asked(terminal, prompt, default, &mut |text| {
        read(text).map(|read| answer = Some(read))
    });
    answer
}

/// Asks `prompt` until `read` takes the answer or the input ends.
fn asked(
    terminal: &mut Terminal<'_>,
    prompt: &str,
    default: Option<&str>,
    read: &mut dyn FnMut(&str) -> Result<(), answers::Refusal>,
) {
    loop {
        let _ = terminal.output.write_all(prompt.as_bytes());
        let _ = terminal.output.flush();
        let mut bytes = Vec::new();
        // An input that cannot be read any further ends like one that ends.
        if !matches!(terminal.input.read_until(b'\n', &mut bytes), Ok(read) if read > 0) {
            let _ = terminal.output.write_all(b"\n");
            return;
        }
        let Ok(line) = String::from_utf8(bytes) else {
            let _ = writeln!(terminal.output, "the answer is not UTF-8 text");
            continue;
        };
        let text = match default {
            Some(default) if line.trim().is_empty() => default,
            _ => line.as_str(),
        };
        match read(text) {
            Ok(()) => return,
            Err(why) => {
                let _ = writeln!(terminal.output, "{why}");
            }
        }
    }
}
