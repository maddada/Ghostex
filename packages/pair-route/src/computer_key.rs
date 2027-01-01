//! Which computer a pairing belongs to. A gxserver keeps each paired computer under the key that
//! computer pairs with, which says nothing about who it is: two computers can have one name. So
//! every computer signs, with that key, that the key is its own.
//!
//! CDXC:RemotePairing 2026-12-29 WHY:
//! Settings > Devices shows a computer once and has one Remove for it, so an app has to know which
//! pairing is that computer's, and must never end or hide another one's. It takes the word of the
//! computer it is connected to, and only with this signature: the computer vouches for the key by
//! handing it over, and the key vouches for the computer by signing its id. So neither a computer
//! that names somebody else's key nor a pairing that claims somebody else's id is believed. The
//! statement holds for as long as the key does, so it needs no time and may be passed on.
use crate::mesh::hex;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ring::{
    digest,
    signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1},
};
use serde::{Deserialize, Serialize};

const DOMAIN: &str = "ghostex-computer-key-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerKey {
    pub public_key: String,
    pub signature: String,
}

/// What the key of the computer `server_id` signs.
pub fn payload(server_id: &str) -> Vec<u8> {
    format!("{DOMAIN}\n{server_id}").into_bytes()
}

impl ComputerKey {
    /// The id a gxserver keeps this key under (`deviceKeyId`), if it is the key of the computer
    /// `server_id`.
    pub fn id_for(&self, server_id: &str) -> Option<String> {
        let key = STANDARD.decode(&self.public_key).ok()?;
        let signature = STANDARD.decode(&self.signature).ok()?;
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &key)
            .verify(&payload(server_id), &signature)
            .ok()?;
        Some(hex(&digest::digest(&digest::SHA256, &key).as_ref()[..16]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{EcdsaKeyPair, KeyPair as _, ECDSA_P256_SHA256_ASN1_SIGNING},
    };

    fn signed_for(server_id: &str) -> ComputerKey {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, key.as_ref(), &random)
            .unwrap();
        ComputerKey {
            public_key: STANDARD.encode(key.public_key()),
            signature: STANDARD.encode(key.sign(&random, &payload(server_id)).unwrap()),
        }
    }

    /// Remove ends the pairing with this key, so nobody may pass one off as another computer's.
    #[test]
    fn a_key_counts_only_for_the_computer_that_signed_it() {
        let (studio, laptop) = (signed_for("studio"), signed_for("laptop"));
        let id = studio.id_for("studio").unwrap();
        assert_eq!(id.len(), 32);
        assert_ne!(Some(id), laptop.id_for("laptop"));
        // Its own key for another computer, and another's key with a signature of its own.
        assert_eq!(studio.id_for("laptop"), None);
        let swapped = ComputerKey {
            public_key: laptop.public_key,
            ..studio
        };
        assert_eq!(swapped.id_for("studio"), None);
        assert_eq!(swapped.id_for("laptop"), None);
    }
}
