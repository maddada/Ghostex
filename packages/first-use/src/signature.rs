//! Ghostex's Ed25519 signature on a component archive
//! (packages/gx-protocol/src/component_signing.rs), checked before anything is unpacked.

use base64::Engine as _;
use ghostex_gx_protocol::component_signing::{
    component_signing_statement, decode_public_key, COMPONENT_SIGNING_PUBLIC_KEY_HEX,
};

/// What a signature covers: one archive as the release sealed it.
pub struct Signed<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub platform: &'a str,
    pub asset_name: &'a str,
    pub sha256: &'a str,
    pub size_bytes: u64,
    pub signature: Option<&'a str>,
}

/// Why an archive is refused. Each host says it in its own words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The release sealed no signature.
    Unsigned,
    /// The public key built into this program can't be read.
    NoKey,
    /// The signature isn't base64.
    Unreadable,
    /// It was made for something else, or by someone else.
    Mismatch,
}

/// Ghostex's key, or (debug builds only, for tests) `GHOSTEX_COMPONENT_SIGNING_PUBLIC_KEY`.
pub fn public_key() -> Option<[u8; 32]> {
    if cfg!(debug_assertions) {
        if let Ok(hex) = std::env::var("GHOSTEX_COMPONENT_SIGNING_PUBLIC_KEY") {
            return decode_public_key(&hex);
        }
    }
    decode_public_key(COMPONENT_SIGNING_PUBLIC_KEY_HEX)
}

/// Checks `signed` against [`public_key`].
pub fn check(signed: &Signed<'_>) -> Result<(), Refused> {
    let signature = signed.signature.ok_or(Refused::Unsigned)?;
    let key = public_key().ok_or(Refused::NoKey)?;
    let signature = base64::engine::general_purpose::STANDARD
        .decode(signature.trim())
        .map_err(|_| Refused::Unreadable)?;
    let statement = component_signing_statement(
        signed.name,
        signed.version,
        signed.platform,
        signed.asset_name,
        signed.sha256,
        signed.size_bytes,
    );
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(statement.as_bytes(), &signature)
        .map_err(|_| Refused::Mismatch)
}
