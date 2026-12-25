//! The phones that may use every computer of a mesh.
//!
//! CDXC:RemotePairing 2026-12-26 DECISION:
//! User (W928): "i want my phone to access all the machines without needing to pair with each
//! machine. just pairing with one of those in the mesh should be enough." Asked whether one
//! approval may count for all of them: "Yes, one approval for all". So a phone let in on one
//! computer is let in on all, also on one that joins later, and taken out on one it is out on all.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! - A phone says who it is on a [`Card`] it signs with its device key, so no computer can put
//!   another SSH key beside a real phone.
//! - A [`LetIn`] is signed by an owner's app for that very card. It counts only while the computer
//!   of that app is in the mesh.
//! - Taking a phone out only closes, so it needs no signature: any computer passes it on. Each
//!   time has a mark of its own, and a [`LetIn`] names the ones its app knew. One it doesn't name
//!   holds, in whatever order they arrive, until the phone is let in again.
//! - Like Easy Connect (`easy.rs`) it travels beside the records, for copies from before it.
use crate::{
    mesh::{can_sign, hash, hex, tailnet, MemberId, Mesh, Signed},
    notes::{Note, Notes, SignedNote},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
};

const CARD_DOMAIN: &str = "ghostex-phone-card-v1\n";
const LET_IN_DOMAIN: &str = "ghostex-mesh-phone-v1\n";
const LET_IN_ID: &[u8] = b"GXMESH1-PHONE\0";
const ROW_DOMAIN: &[u8] = b"GXMESH1-PHONE-ROW\0";
const HOST_DOMAIN: &[u8] = b"GXMESH1-HOST\0";
const VERSION_DOMAIN: &[u8] = b"GXMESH1-PHONES\0";
const MAX_CARD: usize = 4 * 1024;
const MAX_LET_IN: usize = 4 * 1024;
/// So often one phone can be taken out. After that it stays out of this mesh.
const MAX_OUTS: usize = 64;
/// Those that were taken out count, too: they are what keeps them out.
const MAX_PHONES: usize = 256;
const INVALID: &str = "Invalid phone details.";

/// The key a phone approves with after Face ID or a fingerprint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovesWith {
    pub algorithm: String,
    pub public_key: String,
}

/// What a phone brings to every computer. It keeps one for good.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    /// The phone's own device key: what it is known by.
    pub device_key: String,
    pub name: String,
    pub platform: String,
    pub ssh_key: String,
    /// Its Easy Connect key. It counts only on a computer whose Easy Connect is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub easy_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver_key: Option<ApprovesWith>,
    pub n: u64,
}

impl Card {
    /// The exact bytes the phone signs for `body`.
    pub fn signing_payload(body: &str) -> Vec<u8> {
        [CARD_DOMAIN.as_bytes(), body.as_bytes()].concat()
    }

    /// The card, if the phone it is about signed it.
    pub fn open(signed: &Signed) -> Result<Self> {
        ensure!(
            signed.body.len() <= MAX_CARD && signed.signature.len() <= 128,
            INVALID
        );
        let card: Self = serde_json::from_str(&signed.body).context(INVALID)?;
        card.check()?;
        signed.verify(Some(&card.device_key), &Self::signing_payload(&signed.body))?;
        Ok(card)
    }

    fn check(&self) -> Result<()> {
        // These end up on screens and in a file of keys: one line each, nothing hidden.
        let line = |text: &str, most: usize| {
            !text.trim().is_empty() && text.len() <= most && !text.chars().any(hides)
        };
        ensure!(
            can_sign(&self.device_key)
                && line(&self.name, 128)
                && matches!(self.platform.as_str(), "ios" | "android")
                && line(&self.ssh_key, 1024)
                && self.easy_key.as_deref().is_none_or(crate::easy::node_key)
                && self
                    .approver_key
                    .as_ref()
                    .is_none_or(|key| { line(&key.algorithm, 64) && line(&key.public_key, 1024) }),
            INVALID
        );
        Ok(())
    }
}

/// Whether `c` could hide or turn around what is beside it.
fn hides(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// The phone with this very card may use every computer of `mesh`, as the app of `by` said it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LetIn {
    pub mesh: String,
    pub by: MemberId,
    /// The hash of the card, as the phone signed it.
    pub card: String,
    pub n: u64,
    /// The times it was taken out before ([`Phone::outs`]).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub after: BTreeSet<String>,
}

impl LetIn {
    /// The exact text to sign ([`LetIn::signing_payload`]) and send.
    pub fn body(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn signing_payload(body: &str) -> Vec<u8> {
        [LET_IN_DOMAIN.as_bytes(), body.as_bytes()].concat()
    }

    /// For the app of `by` to sign, once its owner let the phone with `card` in.
    pub fn new(mesh: &Mesh, by: &str, card: &Signed, known: &Phones, now_ms: u64) -> Result<Self> {
        ensure!(
            mesh.member(by).is_some(),
            "This computer isn't connected to the others."
        );
        let held = known.get(&Card::open(card)?.device_key);
        let last = held.and_then(Phone::let_in).map_or(0, |last| last.n);
        Ok(Self {
            mesh: mesh.id().to_owned(),
            by: by.to_owned(),
            card: hex(&hash(&[card.body.as_bytes()])),
            n: last.saturating_add(1).max(now_ms),
            after: held.map(|held| held.outs.clone()).unwrap_or_default(),
        })
    }

    /// What `signed` says about `card`, if the app of a computer in `mesh` signed it.
    fn open(signed: &Signed, card: &Signed, mesh: &Mesh) -> Option<Self> {
        (signed.body.len() <= MAX_LET_IN && signed.signature.len() <= 128).then_some(())?;
        let let_in: Self = serde_json::from_str(&signed.body).ok()?;
        let as_written = let_in.body().is_ok_and(|body| body == signed.body);
        let this_card = let_in.card == hex(&hash(&[card.body.as_bytes()]));
        (as_written && this_card && let_in.mesh == mesh.id()).then_some(())?;
        let key = mesh.member(&let_in.by)?.member.owner_key.as_deref();
        let payload = Self::signing_payload(&signed.body);
        signed
            .verify(key.filter(|key| can_sign(key)), &payload)
            .ok()?;
        Some(let_in)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Phone {
    pub card: Signed,
    pub let_in: Signed,
    /// When it was taken out. What it had with one computer alone is over then, too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_ms: Option<u64>,
    /// A mark for each time it was taken out.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    outs: BTreeSet<String>,
}

impl Phone {
    pub fn new(card: Signed, let_in: Signed) -> Self {
        Self {
            card,
            let_in,
            out_ms: None,
            outs: BTreeSet::new(),
        }
    }

    /// Which approval this is.
    pub fn id(&self) -> String {
        hex(&hash(&[LET_IN_ID, self.let_in.body.as_bytes()]))
    }

    /// Those here were checked when they came in.
    pub fn read(&self) -> Option<Card> {
        serde_json::from_str(&self.card.body).ok()
    }

    pub fn let_in(&self) -> Option<LetIn> {
        serde_json::from_str(&self.let_in.body).ok()
    }

    fn rank(&self) -> Option<(u64, &str)> {
        // On a tie every copy keeps the same one.
        Some((self.let_in()?.n, &self.let_in.body))
    }

    /// Takes in what another copy knows of the times it was taken out, `out_ms` the last of them.
    fn hear(&mut self, outs: &BTreeSet<String>, out_ms: Option<u64>, now_ms: u64) {
        let mark = |mark: &&String| mark.len() == 16 && mark.bytes().all(|b| b.is_ascii_hexdigit());
        self.outs.extend(outs.iter().filter(mark).cloned());
        while self.outs.len() > MAX_OUTS {
            self.outs.pop_last();
        }
        let after = self.let_in().map(|let_in| let_in.after).unwrap_or_default();
        self.out_ms = (self.outs.len() == MAX_OUTS || !self.outs.is_subset(&after))
            .then(|| self.out_ms.max(out_ms.map(|at| at.min(now_ms))))
            .map(|at| at.unwrap_or(now_ms));
    }
}

/// Another one each time.
fn mark() -> String {
    let random = ring::rand::generate::<[u8; 8]>(&ring::rand::SystemRandom::new());
    let random = random.map(|random| random.expose()).unwrap_or_default();
    hex(&random)
}

/// The last approval of each phone, by its device key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Phones(BTreeMap<String, Phone>);

impl Phones {
    pub fn one(phone: Phone) -> Self {
        let key = phone.read().map(|card| card.device_key);
        Self(key.map(|key| (key, phone)).into_iter().collect())
    }

    /// Takes in what another computer or the app sent, as far as it counts in `mesh`. Returns
    /// whether anything changed.
    pub fn merge(&mut self, offered: &Self, mesh: &Mesh, now_ms: u64) -> bool {
        let before = self.clone();
        // Whoever let it in may be out by now.
        self.0.retain(|_, phone| {
            let by = phone.let_in().map(|let_in| let_in.by);
            by.is_some_and(|by| mesh.member(&by).is_some())
        });
        for (key, new) in &offered.0 {
            if let Some(held) = self
                .0
                .get_mut(key)
                .filter(|held| held.let_in.body == new.let_in.body)
            {
                held.hear(&new.outs, new.out_ms, now_ms);
                continue;
            }
            let higher = self.0.get(key).and_then(Phone::rank) < new.rank();
            let room = self.0.len() < MAX_PHONES || self.0.contains_key(key);
            if !higher
                || !room
                || !Card::open(&new.card).is_ok_and(|card| card.device_key == *key)
                || LetIn::open(&new.let_in, &new.card, mesh).is_none()
            {
                // An older approval, and maybe one it was taken out after.
                if let Some(held) = self.0.get_mut(key) {
                    held.hear(&new.outs, new.out_ms, now_ms);
                }
                continue;
            }
            let mut taken = Phone::new(new.card.clone(), new.let_in.clone());
            taken.hear(&new.outs, new.out_ms, now_ms);
            if let Some(held) = self.0.get(key) {
                taken.hear(&held.outs, held.out_ms, now_ms);
            }
            self.0.insert(key.clone(), taken);
        }
        *self != before
    }

    /// Takes the phone with this device key out. Returns whether that is news.
    pub fn take_out(&mut self, key: &str, now_ms: u64) -> bool {
        let live = self.0.get_mut(key).filter(|phone| phone.out_ms.is_none());
        let Some(phone) = live else { return false };
        let mark = mark();
        phone.hear(&BTreeSet::from([mark]), Some(now_ms), now_ms);
        true
    }

    pub fn get(&self, key: &str) -> Option<&Phone> {
        self.0.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Phone)> {
        self.0.iter().map(|(key, phone)| (key.as_str(), phone))
    }

    /// Those that may use the computers now.
    pub fn live(&self) -> impl Iterator<Item = (&Phone, Card)> {
        let live = self.0.values().filter(|phone| phone.out_ms.is_none());
        live.filter_map(|phone| Some((phone, phone.read()?)))
    }

    /// Whether every approval in `offered` is one of these, and none was taken out since.
    pub fn hold(&self, offered: &Self) -> bool {
        offered.0.iter().all(|(key, new)| {
            self.0.get(key).is_some_and(|held| {
                held.let_in == new.let_in && held.card == new.card && held.out_ms.is_none()
            })
        })
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What a file or gxserver hands over, as far as it counts in `mesh`.
    pub fn checked(self, mesh: &Mesh, now_ms: u64) -> Self {
        let mut checked = Self::default();
        checked.merge(&self, mesh, now_ms);
        checked
    }
}

/// What a phone needs to reach a computer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub user: String,
    pub platform: String,
    /// The port of its SSH server, and whether that takes sign-ins now.
    pub ssh_port: u16,
    pub ssh: bool,
    /// gxserver's own port.
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale: Option<IpAddr>,
    /// Where phones find it over Easy Connect. Empty while its owner has that off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub easy: Vec<EasyAddress>,
    /// The approvals ([`Phone::id`]) it has followed: those phones can come.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ready: Vec<String>,
    /// Those that still need one click there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    pub n: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EasyAddress {
    pub address: String,
    pub relay: String,
    pub kind: String,
}

impl Note for Host {
    const DOMAIN: &'static [u8] = HOST_DOMAIN;
    const MOST: usize = 48 * 1024;
    const INVALID: &'static str = "These details aren't from that computer.";

    fn check(&self) -> Result<()> {
        let line =
            |text: &str| !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(hides);
        let id = |id: &String| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit());
        ensure!(
            line(&self.user)
                && line(&self.platform)
                && self.ssh_port > 0
                && self.port > 0
                && self.tailscale.is_none_or(tailnet)
                && self.easy.len() <= 4
                && self.easy.iter().all(|at| {
                    line(&at.address)
                        && at.address.starts_with("tc")
                        && line(&at.relay)
                        && line(&at.kind)
                })
                && self.ready.len() + self.waiting.len() <= MAX_PHONES
                && self.ready.iter().chain(&self.waiting).all(id),
            "Invalid computer details."
        );
        Ok(())
    }

    fn n(&self) -> u64 {
        self.n
    }
}

pub type SignedHost = SignedNote<Host>;
pub type Hosts = Notes<Host>;

/// The id a phone's pairing gets on the computer `server_id`, for the approval `id`: another one
/// on each, so what the phone signs for one says nothing to another.
pub fn row_id(server_id: &str, id: &str) -> String {
    let hash = hash(&[ROW_DOMAIN, server_id.as_bytes(), id.as_bytes()]);
    format!("{ROW}{}", &hex(&hash)[..32])
}

/// Whether a pairing with this id came through the mesh.
pub fn is_row(id: &str) -> bool {
    id.starts_with(ROW)
}
const ROW: &str = "mesh-";

/// Two copies with the same one hold the same phones and computers' details.
pub fn version(phones: &Phones, hosts: &Hosts, mesh: &Mesh) -> [u8; 32] {
    let mut parts = vec![VERSION_DOMAIN.to_vec()];
    for (key, phone) in &phones.0 {
        parts.push(key.clone().into_bytes());
        parts.push(phone.let_in.body.clone().into_bytes());
        let out = phone.out_ms.map(|at| at.to_string());
        parts.push(out.unwrap_or_default().into_bytes());
        for mark in &phone.outs {
            parts.push(mark.clone().into_bytes());
        }
    }
    hosts.mark(mesh, &mut parts);
    let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    hash(&parts)
}

#[cfg(test)]
mod tests;
