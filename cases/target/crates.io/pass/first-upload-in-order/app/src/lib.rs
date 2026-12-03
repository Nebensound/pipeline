//! A crate for a test case of the publish target `crates.io`, depending on `lib`.

/// Two steps after `value`.
#[must_use]
pub fn twice(value: u8) -> u8 {
    lib::next(lib::next(value))
}
