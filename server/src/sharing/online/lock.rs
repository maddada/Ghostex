//! Locks a page before it leaves the computer: the file on GitHub Pages is public, so only the link
//! opens it. loader.html opens it again in the visitor's browser.
//!
//! CDXC:Sharing 2026-12-28 WHY:
//! The key is 256 random bits after the `#` of the link, which a browser never sends, so neither GitHub nor anyone who copies the file can read the page. A passcode alone would not do: whoever copies the file can try all million codes at home, so it only comes on top of the key, for a link that reached someone else.
//!
//! The file: `GXP1`, one byte (1 with a passcode), 12 bytes of nonce, then AES-256-GCM over the
//! gzipped JSON. The page's id and that byte are bound to it, so a file can't be passed off as another.

use std::{io::Write as _, num::NonZeroU32};

use aes_gcm::{
    aead::{Aead, KeyInit, Nonce, Payload},
    Aes256Gcm,
};
use rand::TryRng;
use ring::pbkdf2;

const MAGIC: &[u8] = b"GXP1";
/// loader.html repeats it.
const PASSCODE_ROUNDS: u32 = 600_000;

pub(super) struct Locked {
    pub(super) key: [u8; 32],
    pub(super) file: Vec<u8>,
}

/// BLOCKING, about a quarter of a second with a passcode.
pub(super) fn lock(id: &str, plain: &[u8], passcode: Option<&str>) -> Result<Locked, String> {
    let failed = || "The page could not be locked, so it was not put online.".to_string();
    let key: [u8; 32] = random().ok_or_else(failed)?;
    let nonce: [u8; 12] = random().ok_or_else(failed)?;
    let coded = u8::from(passcode.is_some());
    let mut lock_key = key;
    if let Some(passcode) = passcode {
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(PASSCODE_ROUNDS).ok_or_else(failed)?,
            &key,
            passcode.as_bytes(),
            &mut lock_key,
        );
    }
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(plain).map_err(|_| failed())?;
    let packed = gzip.finish().map_err(|_| failed())?;
    let sealed = Aes256Gcm::new_from_slice(&lock_key)
        .map_err(|_| failed())?
        .encrypt(
            &Nonce::<Aes256Gcm>::from(nonce),
            Payload {
                msg: &packed,
                aad: format!("{id}{coded}").as_bytes(),
            },
        )
        .map_err(|_| failed())?;
    let mut file = Vec::with_capacity(MAGIC.len() + 1 + nonce.len() + sealed.len());
    file.extend_from_slice(MAGIC);
    file.push(coded);
    file.extend_from_slice(&nonce);
    file.extend_from_slice(&sealed);
    Ok(Locked { key, file })
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    rand::rngs::SysRng.try_fill_bytes(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(id: &str, locked: &[u8], key: &[u8]) -> Option<Vec<u8>> {
        let nonce: [u8; 12] = locked[5..17].try_into().ok()?;
        Aes256Gcm::new_from_slice(key)
            .ok()?
            .decrypt(
                &Nonce::<Aes256Gcm>::from(nonce),
                Payload {
                    msg: &locked[17..],
                    aad: format!("{id}{}", locked[4]).as_bytes(),
                },
            )
            .ok()
    }

    #[test]
    fn a_public_file_shows_nothing_and_opens_only_with_its_own_key() {
        let page = "Lake weekend ".repeat(50);
        let one = lock("a1", page.as_bytes(), None).unwrap();
        let two = lock("a1", page.as_bytes(), None).unwrap();
        assert!(!one.file.windows(4).any(|bytes| bytes == b"Lake"));
        assert_ne!(one.key, two.key);
        assert_ne!(one.file, two.file);
        assert!(open("a1", &one.file, &one.key).is_some());
        assert!(open("a1", &one.file, &two.key).is_none());
        assert!(open("b2", &one.file, &one.key).is_none());
    }

    #[test]
    fn with_a_passcode_the_link_alone_does_not_open_it() {
        let locked = lock("a1", b"Lake weekend", Some("123456")).unwrap();
        assert_eq!(locked.file[4], 1);
        assert!(open("a1", &locked.file, &locked.key).is_none());
        let mut unmarked = locked.file.clone();
        unmarked[4] = 0;
        assert!(open("a1", &unmarked, &locked.key).is_none());
    }
}
