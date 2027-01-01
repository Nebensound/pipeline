//! The signatures of release assets: an Ed25519 signature (RFC 8032) of every
//! asset of a build whose register entry asks for it (`signed`), attached to
//! the release beside the asset.
//!
//! A device that fetches an asset and runs it cannot ask GitHub's attestation
//! of the release the way the pipeline does, with gh. It holds the asset
//! against its signature and a public key it was given once, so that it takes
//! only what the release stage signed, and no file somebody attached to a
//! release by hand.
//!
//! The signature is of the bytes of the asset as they stand, and its file,
//! the asset's name with [`SUFFIX`], holds the 64 bytes of the signature and
//! nothing else. Ed25519 draws no random number, so the same asset and key
//! give the same signature, and a re-run keeps the one a draft holds.
//!
//! The private key comes from the environment alone ([`KEY`]). No message
//! repeats any of it, and it is written nowhere.

use std::fs;

use ed25519_dalek::pkcs8::DecodePrivateKey as _;
use ed25519_dalek::{Signer as _, SigningKey};
use sha2::{Digest as _, Sha256};

use super::artifacts::hex;
use super::assets::Archive;
use super::ghcr::base64;

/// The variable that holds the private key, in the PEM form of PKCS#8, as
/// `openssl genpkey -algorithm ed25519` writes it.
pub const KEY: &str = "RELEASE_SIGNING_KEY";

/// What the name of a signature adds to the name of its asset.
pub const SUFFIX: &str = ".sig";

/// What signs the assets of a release.
pub struct Signer(SigningKey);

impl Signer {
    /// Reads the private key the run handed in, for the assets of `build`.
    ///
    /// # Errors
    ///
    /// When the run handed in none, or one that is no Ed25519 key in the form
    /// [`KEY`] takes. The sentence names the build and the variable, and
    /// repeats nothing of the key.
    pub fn read(key: Option<&str>, build: &str) -> Result<Self, String> {
        let asked = format!("the build {build} asks for a signature of what it hands on");
        let key = key.ok_or_else(|| {
            format!(
                "{asked}, and the run holds no key to sign with: {KEY} is not set. It is a \
                 secret of the organization, which has to be open to this repository"
            )
        })?;
        SigningKey::from_pkcs8_pem(key.trim())
            .map(Self)
            .map_err(|_| {
                format!(
                    "{asked}, and {KEY} holds no Ed25519 private key in the PEM form of \
                     PKCS#8, as `openssl genpkey -algorithm ed25519` writes it"
                )
            })
    }

    /// The public key its signatures are held against: its 32 bytes in
    /// Base64.
    #[must_use]
    pub fn public(&self) -> String {
        base64(self.0.verifying_key().as_bytes())
    }

    /// The signature of the archive, in a file beside it.
    ///
    /// # Errors
    ///
    /// When the archive cannot be read or its signature cannot be written.
    pub fn sign(&self, archive: &Archive) -> Result<Archive, String> {
        let name = format!("{}{SUFFIX}", archive.name);
        let file = archive.file.with_file_name(&name);
        let signature = fs::read(&archive.file)
            .map(|bytes| self.0.sign(&bytes).to_bytes())
            .and_then(|signature| fs::write(&file, signature).map(|()| signature))
            .map_err(|error| format!("{} cannot be signed: {error}", archive.name))?;
        Ok(Archive {
            name,
            file,
            sha256: hex(&Sha256::digest(signature)),
        })
    }
}
