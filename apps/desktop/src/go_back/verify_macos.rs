//! macOS DMG signature verification for downgrading (W1559).
//!
//! Sparkle 2 signs the raw DMG bytes directly with Ed25519 (`sparkle:edSignature` in `appcast.xml`)
//! using the private counterpart of `SUPublicEDKey` stamped into the bundle by
//! `apps/desktop/scripts/build-macos-app.sh`. Verification runs BEFORE mounting the DMG.
//! Compiled on all platforms so unit tests run in Linux CI as well.

#![allow(dead_code)] // Used on macOS at runtime and on all platforms in unit tests.

use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use base64::Engine as _;
use ring::signature::{ED25519, UnparsedPublicKey};

/// The Sparkle Ed25519 public key shipped in `Info.plist` (`SUPublicEDKey`,
/// `apps/desktop/scripts/build-macos-app.sh`).
pub(crate) const GHOSTEX_SPARKLE_PUBLIC_ED_KEY: &str =
    "AGWDPeMqfhmbjt8Pbk+VTC9fDfXAYq+cZoLGCYuGn70=";

/// Hard upper bound for a Ghostex macOS DMG download (real DMGs are ~70–130 MB).
pub(crate) const MAX_DMG_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Verifies that `dmg_path` has exact length `expected_length` and that its raw bytes carry a valid
/// Ed25519 signature `ed_signature_b64` under `public_key_b64`.
pub(crate) fn verify_macos_dmg_file(
    dmg_path: &Path,
    expected_length: u64,
    ed_signature_b64: &str,
    public_key_b64: &str,
) -> Result<(), String> {
    if expected_length == 0 || expected_length > MAX_DMG_BYTES {
        return Err(format!(
            "Invalid macOS disk image size in feed ({expected_length} bytes)."
        ));
    }
    let meta = std::fs::metadata(dmg_path)
        .map_err(|error| format!("Could not inspect downloaded disk image: {error}"))?;
    if meta.len() != expected_length {
        return Err(format!(
            "Downloaded disk image size mismatch (got {} bytes, expected {expected_length}).",
            meta.len()
        ));
    }
    let mut file = File::open(dmg_path)
        .map_err(|error| format!("Could not open downloaded disk image: {error}"))?;
    let mut bytes = Vec::with_capacity(expected_length as usize);
    file.by_ref()
        .take(MAX_DMG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read downloaded disk image: {error}"))?;
    verify_macos_dmg_bytes(&bytes, expected_length, ed_signature_b64, public_key_b64)
}

/// Verifies raw DMG `bytes` against `expected_length`, `ed_signature_b64`, and `public_key_b64`.
pub(crate) fn verify_macos_dmg_bytes(
    bytes: &[u8],
    expected_length: u64,
    ed_signature_b64: &str,
    public_key_b64: &str,
) -> Result<(), String> {
    if expected_length == 0 || expected_length > MAX_DMG_BYTES {
        return Err(format!(
            "Invalid macOS disk image size in feed ({expected_length} bytes)."
        ));
    }
    if bytes.len() as u64 != expected_length {
        return Err(format!(
            "Downloaded disk image size mismatch (got {} bytes, expected {expected_length}).",
            bytes.len()
        ));
    }
    let public_key = decode_fixed_base64::<32>(public_key_b64, "Sparkle Ed25519 public key")?;
    let signature = decode_fixed_base64::<64>(ed_signature_b64, "Sparkle Ed25519 signature")?;
    UnparsedPublicKey::new(&ED25519, &public_key)
        .verify(bytes, &signature)
        .map_err(|_| {
            "The downloaded macOS disk image failed Sparkle Ed25519 signature verification."
                .to_string()
        })
}

fn decode_fixed_base64<const N: usize>(value: &str, label: &str) -> Result<[u8; N], String> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .map_err(|_| format!("Malformed base64 in {label}."))?;
    decoded
        .try_into()
        .map_err(|_| format!("Unexpected length in {label} (expected {N} bytes)."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair as _};

    #[test]
    fn shipped_sparkle_public_key_is_valid_32_byte_ed25519_key() {
        let key = decode_fixed_base64::<32>(GHOSTEX_SPARKLE_PUBLIC_ED_KEY, "SUPublicEDKey")
            .expect("shipped SUPublicEDKey must decode to 32 bytes");
        assert_eq!(key.len(), 32);
    }

    #[test]
    fn ed25519_raw_dmg_verification_accepts_valid_and_rejects_tampered() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_b64 = base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref());

        let payload = b"synthetic macOS DMG payload bytes for Ghostex downgrade verification";
        let sig = pair.sign(payload);
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig.as_ref());

        // Valid raw bytes pass.
        verify_macos_dmg_bytes(payload, payload.len() as u64, &sig_b64, &pub_b64).unwrap();

        // One flipped byte is rejected.
        let mut tampered = payload.to_vec();
        tampered[10] ^= 0x01;
        assert!(
            verify_macos_dmg_bytes(&tampered, tampered.len() as u64, &sig_b64, &pub_b64).is_err()
        );

        // Wrong expected length is rejected.
        assert!(
            verify_macos_dmg_bytes(payload, payload.len() as u64 + 1, &sig_b64, &pub_b64).is_err()
        );

        // Different key (the real shipped key) rejects this synthetic signature.
        assert!(
            verify_macos_dmg_bytes(
                payload,
                payload.len() as u64,
                &sig_b64,
                GHOSTEX_SPARKLE_PUBLIC_ED_KEY,
            )
            .is_err()
        );

        // Malformed base64 signature is rejected.
        assert!(
            verify_macos_dmg_bytes(
                payload,
                payload.len() as u64,
                "not-valid-base64!!!",
                &pub_b64
            )
            .is_err()
        );
    }

    /// Optional manual verification against a real published DMG and its `sparkle:edSignature`:
    /// `GHOSTEX_VERIFY_DMG=/path/to/ghostex-X-arm64.dmg GHOSTEX_VERIFY_DMG_SIG=... cargo test -- --ignored`
    #[test]
    #[ignore]
    fn real_release_dmg_verifies_against_shipped_sparkle_key() {
        let dmg = std::env::var("GHOSTEX_VERIFY_DMG").expect("GHOSTEX_VERIFY_DMG");
        let sig = std::env::var("GHOSTEX_VERIFY_DMG_SIG").expect("GHOSTEX_VERIFY_DMG_SIG");
        let path = Path::new(&dmg);
        let len = std::fs::metadata(path).unwrap().len();
        verify_macos_dmg_file(path, len, &sig, GHOSTEX_SPARKLE_PUBLIC_ED_KEY).unwrap();
    }
}
