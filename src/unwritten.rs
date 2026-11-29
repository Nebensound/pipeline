//! `nebensound-repo unwritten build`: a build the register knows and nobody
//! has written a building block for yet, failed by name.
//!
//! A build without a block would otherwise report nothing and leave a pull
//! request without a signal. So the step `Not written yet` of a build's job
//! fails for it by name and says where its block is to be written. What has a
//! block is a list in the step itself (`WRITTEN_BUILDS`), which `cargo xtask
//! check` holds to the blocks that exist; the step hands it in as it is, with
//! the build of the unit's matrix entry.
//!
//! The checks, the version writers and the publish targets the run asks for
//! and nobody has written yet are found by the reading entry of the checks
//! ([`crate::entry::unwritten`]), which has the checkout; so are the builds,
//! in every run of a unit that declares one. The step of the build's job stays
//! until the builds are cut like the checks.

use crate::workflow::Log;

/// Reads a list of names, as a step hands in `WRITTEN_BUILDS`.
///
/// # Errors
///
/// Returns a sentence naming `what` when the text is no JSON list of names.
pub fn names(text: &str, what: &str) -> Result<Vec<String>, String> {
    serde_json::from_str::<Vec<String>>(text)
        .map_err(|error| format!("{what} is no JSON list of names: {error}"))
}

/// The build of the unit at `unit` (`planned`), held against the builds that
/// have a block: whether it has one.
pub fn build(unit: &str, planned: &str, written: &[String], log: &mut Log<'_>) -> bool {
    if written.iter().any(|build| build == planned) {
        log.line(&format!(
            "The build '{planned}' of '{unit}' has a building block."
        ));
        return true;
    }
    log.error(&format!(
        "The build '{planned}' has no building block yet, so '{unit}' is not built. It is to be \
         written under .github/actions/build-{planned}."
    ));
    false
}
