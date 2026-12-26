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
//!   time has a mark of its own, kept by the phone's device key and apart from the approvals, so
//!   it also holds for a phone nobody here has heard of yet and after its approval is gone. A
//!   [`LetIn`] names the marks its app knew. One it doesn't name holds, in whatever order they
//!   arrive, until the phone is let in again. No time is compared: clocks differ.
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
const FOLLOWED_DOMAIN: &[u8] = b"GXMESH1-FOLLOWED\0";
const OUT_DOMAIN: &[u8] = b"GXMESH1-PHONE-OUT\0";
const SHORT_DOMAIN: &[u8] = b"GXMESH1-PHONE-KEY\0";
const VERSION_DOMAIN: &[u8] = b"GXMESH1-PHONES\0";
const MAX_CARD: usize = 4 * 1024;
const MAX_LET_IN: usize = 4 * 1024;
/// So often one phone can be taken out. After that it stays out of this mesh.
const MAX_OUTS: usize = 64;
/// So many are let in, and so many taken out, by the word of the others.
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
    /// The times it was taken out before ([`Phones::outs`]).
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
        let key = Card::open(card)?.device_key;
        let last = known.get(&key).and_then(Phone::let_in);
        let last = last.map_or(0, |last| last.n);
        Ok(Self {
            mesh: mesh.id().to_owned(),
            by: by.to_owned(),
            card: hex(&hash(&[card.body.as_bytes()])),
            n: last.saturating_add(1).max(now_ms),
            after: known.outs(&key).cloned().unwrap_or_default(),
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
}

impl Phone {
    pub fn new(card: Signed, let_in: Signed) -> Self {
        Self { card, let_in }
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
}

/// Another one each time.
fn mark() -> String {
    let random = ring::rand::generate::<[u8; 8]>(&ring::rand::SystemRandom::new());
    let random = random.map(|random| random.expose()).unwrap_or_default();
    hex(&random)
}

/// A mark for each time a phone was taken out, by its device key.
pub type Outs = BTreeMap<String, BTreeSet<String>>;

/// The last approval of each phone and the times it was taken out, by its device key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Phones {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    let_in: BTreeMap<String, Phone>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    outs: Outs,
}

impl Phones {
    pub fn one(phone: Phone) -> Self {
        let key = phone.read().map(|card| card.device_key);
        Self {
            let_in: key.map(|key| (key, phone)).into_iter().collect(),
            outs: Outs::new(),
        }
    }

    /// Takes in what another computer or the app sent, as far as it counts in `mesh`. Returns
    /// whether anything changed.
    pub fn merge(&mut self, offered: &Self, mesh: &Mesh) -> bool {
        let before = self.clone();
        // Whoever let it in may be out by now. The marks stay.
        self.let_in.retain(|_, phone| {
            let by = phone.let_in().map(|let_in| let_in.by);
            by.is_some_and(|by| mesh.member(&by).is_some())
        });
        for (key, new) in &offered.let_in {
            let higher = self.let_in.get(key).and_then(Phone::rank) < new.rank();
            let room = self.let_in.len() < MAX_PHONES || self.let_in.contains_key(key);
            if higher
                && room
                && Card::open(&new.card).is_ok_and(|card| card.device_key == *key)
                && LetIn::open(&new.let_in, &new.card, mesh).is_some()
            {
                self.let_in.insert(key.clone(), new.clone());
            }
        }
        self.hear(&offered.outs);
        *self != before
    }

    /// Takes in only the marks another copy has. Returns whether any is news.
    pub fn hear(&mut self, outs: &Outs) -> bool {
        let before = self.outs.clone();
        let mark = |mark: &&String| mark.len() == 16 && mark.bytes().all(|b| b.is_ascii_hexdigit());
        for (key, marks) in outs {
            let known = self.outs.contains_key(key) || self.let_in.contains_key(key);
            let room = known || self.outs.len() < MAX_PHONES;
            if room && can_sign(key) && marks.iter().any(|one| mark(&one)) {
                self.put(key, marks.iter().filter(mark).cloned());
            }
        }
        self.outs != before
    }

    fn put(&mut self, key: &str, marks: impl Iterator<Item = String>) {
        let held = self.outs.entry(key.to_owned()).or_default();
        held.extend(marks);
        while held.len() > MAX_OUTS {
            held.pop_last();
        }
    }

    /// Takes the phone with this device key out, let in or not. Returns the mark.
    pub fn take_out(&mut self, key: &str) -> String {
        let mark = mark();
        self.put(key, std::iter::once(mark.clone()));
        mark
    }

    /// Drops marks nobody else has heard of.
    pub fn unmark(&mut self, key: &str, marks: &BTreeSet<String>) {
        if let Some(held) = self.outs.get_mut(key) {
            held.retain(|mark| !marks.contains(mark));
        }
        self.outs.retain(|_, held| !held.is_empty());
    }

    /// For another mesh: nobody is let in there yet.
    pub fn forget_approvals(&mut self) {
        self.let_in.clear();
    }

    pub fn get(&self, key: &str) -> Option<&Phone> {
        self.let_in.get(key)
    }

    /// The times the phone with this device key was taken out.
    pub fn outs(&self, key: &str) -> Option<&BTreeSet<String>> {
        self.outs.get(key)
    }

    pub fn all_outs(&self) -> &Outs {
        &self.outs
    }

    /// The device keys of the phones that were let in, also of those that are out since.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.let_in.keys().map(String::as_str)
    }

    /// Whether the phone with this device key may use the computers now.
    pub fn is_live(&self, key: &str) -> bool {
        self.let_in.get(key).is_some_and(|phone| {
            self.outs.get(key).is_none_or(|outs| {
                let after = phone.let_in().map(|let_in| let_in.after);
                outs.len() < MAX_OUTS && outs.is_subset(&after.unwrap_or_default())
            })
        })
    }

    /// Those that may use the computers now.
    pub fn live(&self) -> impl Iterator<Item = (&Phone, Card)> {
        let live = self.let_in.iter().filter(|(key, _)| self.is_live(key));
        live.filter_map(|(_, phone)| Some((phone, phone.read()?)))
    }

    /// Whether every approval in `offered` is one of these, and none was taken out since.
    pub fn hold(&self, offered: &Self) -> bool {
        offered.let_in.iter().all(|(key, new)| {
            let held = self.let_in.get(key);
            held.is_some_and(|held| held.let_in == new.let_in && held.card == new.card)
                && self.is_live(key)
        })
    }

    /// What a file or gxserver hands over, as far as it counts in `mesh`.
    pub fn checked(self, mesh: &Mesh) -> Self {
        let mut checked = Self::default();
        checked.merge(&self, mesh);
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

/// What a computer says about the phones that were taken out: which it has followed, and what is
/// left there. One from before it says nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Followed {
    /// The [`out_id`]s it has followed.
    pub outs: BTreeSet<String>,
    /// The [`short_key`]s of the phones that have a pairing there.
    pub paired: BTreeSet<String>,
    /// Those that are out while their SSH key is still there.
    pub lines: BTreeSet<String>,
    /// Those of `paired` that sign in there with an SSH login of their own, which stays when they
    /// are out.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub own_login: BTreeSet<String>,
    pub n: u64,
}

impl Followed {
    /// The most of each it says.
    pub const MOST: usize = 2 * MAX_PHONES;
}

impl Note for Followed {
    const DOMAIN: &'static [u8] = FOLLOWED_DOMAIN;
    const MOST: usize = 64 * 1024;
    const INVALID: &'static str = "These details aren't from that computer.";

    fn check(&self) -> Result<()> {
        let id = |id: &String| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
        for ids in [&self.outs, &self.paired, &self.lines, &self.own_login] {
            ensure!(
                ids.len() <= Self::MOST && ids.iter().all(id),
                "Invalid computer details."
            );
        }
        Ok(())
    }

    fn n(&self) -> u64 {
        self.n
    }
}

pub type SignedFollowed = SignedNote<Followed>;
pub type AllFollowed = Notes<Followed>;

/// These very times the phone with this device key was taken out.
pub fn out_id(key: &str, marks: &BTreeSet<String>) -> String {
    let parts = [OUT_DOMAIN, key.as_bytes()];
    let marks = marks.iter().map(|mark| mark.as_bytes());
    hex(&hash(&parts.into_iter().chain(marks).collect::<Vec<_>>()))[..32].to_owned()
}

/// A phone's device key in a [`Followed`] note.
pub fn short_key(key: &str) -> String {
    hex(&hash(&[SHORT_DOMAIN, key.as_bytes()]))[..32].to_owned()
}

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
pub fn version(phones: &Phones, hosts: &Hosts, followed: &AllFollowed, mesh: &Mesh) -> [u8; 32] {
    let mut parts = vec![VERSION_DOMAIN.to_vec()];
    for (key, phone) in &phones.let_in {
        parts.push(key.clone().into_bytes());
        parts.push(phone.let_in.body.clone().into_bytes());
    }
    parts.push(b"outs".to_vec());
    for (key, marks) in &phones.outs {
        parts.push(key.clone().into_bytes());
        parts.extend(marks.iter().map(|mark| mark.clone().into_bytes()));
    }
    hosts.mark(mesh, &mut parts);
    parts.push(b"followed".to_vec());
    followed.mark(mesh, &mut parts);
    let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    hash(&parts)
}

#[cfg(test)]
mod tests;
