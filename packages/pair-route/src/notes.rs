//! What a computer in a mesh says about itself, signed with the key of its place: any computer may
//! pass it on to one that can't reach its owner yet, and none can change it.
use crate::{
    mesh::{hash, MemberId, Mesh},
    End, Identity,
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rustls::pki_types::CertificateDer;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{collections::BTreeMap, marker::PhantomData};

pub trait Note: Serialize + DeserializeOwned {
    /// What the signature is for, so it never counts as one for anything else.
    const DOMAIN: &'static [u8];
    /// The longest one.
    const MOST: usize;
    const INVALID: &'static str;

    fn check(&self) -> Result<()>;
    /// Only grows, so an older one never takes a newer one's place.
    fn n(&self) -> u64;
}

#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
pub struct SignedNote<T> {
    pub body: String,
    pub signature: String,
    #[serde(skip)]
    of: PhantomData<fn() -> T>,
}

impl<T> Clone for SignedNote<T> {
    fn clone(&self) -> Self {
        Self {
            body: self.body.clone(),
            signature: self.signature.clone(),
            of: PhantomData,
        }
    }
}

impl<T> PartialEq for SignedNote<T> {
    fn eq(&self, other: &Self) -> bool {
        self.body == other.body && self.signature == other.signature
    }
}

impl<T> std::fmt::Debug for SignedNote<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.body)
    }
}

impl<T: Note> SignedNote<T> {
    pub fn new(me: &Identity, note: &T) -> Result<Self> {
        note.check()?;
        let body = serde_json::to_string(note)?;
        ensure!(body.len() <= T::MOST, T::INVALID);
        let signature = STANDARD.encode(me.sign(&payload::<T>(&me.public, &body))?);
        Ok(Self {
            body,
            signature,
            of: PhantomData,
        })
    }

    /// What it says, if the computer behind `end` signed it for that place.
    pub fn open(&self, end: &End) -> Result<T> {
        ensure!(
            self.body.len() <= T::MOST && self.signature.len() <= 128,
            T::INVALID
        );
        let signature = STANDARD.decode(&self.signature).context(T::INVALID)?;
        let certificate = CertificateDer::from(&end.certificate[..]);
        webpki::EndEntityCert::try_from(&certificate)
            .ok()
            .and_then(|cert| {
                let payload = payload::<T>(end, &self.body);
                cert.verify_signature(webpki::ring::ECDSA_P256_SHA256, &payload, &signature)
                    .ok()
            })
            .context(T::INVALID)?;
        let note: T = serde_json::from_str(&self.body)?;
        note.check()?;
        Ok(note)
    }
}

fn payload<T: Note>(end: &End, body: &str) -> Vec<u8> {
    [T::DOMAIN, &hash(&[&end.certificate]), body.as_bytes()].concat()
}

/// The newest note of each computer in a mesh.
#[derive(Serialize, Deserialize)]
#[serde(transparent, bound = "")]
pub struct Notes<T>(BTreeMap<MemberId, SignedNote<T>>);

impl<T> Default for Notes<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T> Clone for Notes<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Notes<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T> std::fmt::Debug for Notes<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: Note> Notes<T> {
    pub fn one(id: MemberId, note: SignedNote<T>) -> Self {
        Self(BTreeMap::from([(id, note)]))
    }

    /// Takes in the newer notes of computers that are in. Returns whether anything changed.
    pub fn merge(&mut self, offered: &Self, mesh: &Mesh) -> bool {
        let mut changed = false;
        for (id, new) in &offered.0 {
            let Some(listed) = mesh.member(id).filter(|_| self.0.get(id) != Some(new)) else {
                continue;
            };
            let Ok(note) = new.open(&listed.member.end) else {
                continue;
            };
            if self.get(id).is_none_or(|old| old.n() < note.n()) {
                self.0.insert(id.clone(), new.clone());
                changed = true;
            }
        }
        changed
    }

    /// Those here were checked when they came in.
    pub fn get(&self, id: &str) -> Option<T> {
        serde_json::from_str(&self.0.get(id)?.body).ok()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, T)> {
        self.0
            .keys()
            .filter_map(|id| Some((id.as_str(), self.get(id)?)))
    }

    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|id, _| keep(id));
    }

    /// Whether every note in here is really its computer's: what a file or the app hands over.
    pub fn checked(self, mesh: &Mesh) -> Self {
        let mut checked = Self::default();
        checked.merge(&self, mesh);
        checked
    }

    /// Adds what tells two copies apart to `parts`.
    pub(crate) fn mark(&self, mesh: &Mesh, parts: &mut Vec<Vec<u8>>) {
        for (id, note) in self.0.iter().filter(|(id, _)| mesh.member(id).is_some()) {
            parts.push(id.clone().into_bytes());
            parts.push(note.body.clone().into_bytes());
        }
    }
}
