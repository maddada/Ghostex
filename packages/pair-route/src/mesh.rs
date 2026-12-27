//! The mesh: the user's computers, each let in by one signed record. Every two of them get a link
//! of their own over the pair transport, so a new computer is approved once, not pair by pair.
//!
//! CDXC:RemotePairing 2026-12-22 DECISION:
//! User (W720 "like a mesh where pcs get added to this mesh"; Q2198 to Q2200): one approval puts a
//! computer in the mesh and links it with every other computer; the user picks the mesh hub, and
//! Ghostex only offers to move it; removing a computer ends its access on every computer.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! Each click is one record that says only that click: add this computer, remove that one, switch
//! this one, use that hub. The first draft signed a whole new list per click, and its review
//! showed that one signature then vouched for things nobody clicked, and that one bad computer
//! could fill or skip the shared history so it could not be removed. Records have no order: every
//! copy holds a set and works out the same answer from it.
//! - A record counts when the owner key of a computer in the mesh signed it. gxserver holds no
//!   such key, so a program that takes over one gxserver can't add a computer.
//! - Additions and removals are never dropped. A removal counts for good, from anyone who was ever
//!   let in, whatever happens to its signer later. An earlier version dropped what a removed
//!   computer's additions had signed, and its review showed that this brought other removed
//!   computers back.
//! - What the removed computer added goes with it, except the computers the removal names.
//! - An off switch counts until an on that names it, so an on signed without knowing about it
//!   can't undo it. One a computer set for itself can only be undone there.
//! - A removed computer that is added again stays off until an on that stands for every removal of
//!   it so far. Records have no order, so an addition from a copy that hadn't heard of a removal
//!   looks like one made to take it back. Adding it on purpose signs that on.
//! - Since nothing is dropped, a hostile computer can fill the history. Then every computer is off
//!   on every copy and the user starts a new mesh. It could already do as much harm by removing
//!   everyone, and it gains nothing.
use crate::{End, Pair};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ring::{
    digest,
    signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
};

/// Whether Agent access starts on for a computer that is added.
///
/// CDXC:RemotePairing 2026-12-22 DECISION:
/// The user's answer on the W731 page: "on", as in Q2200 the day before. It takes the place of
/// "Agent access off by default" from that work's brief. The dialog that adds a computer shows the
/// switch, so it can be turned off before the computer is in.
pub const NEW_MEMBER_ACCESS_ON: bool = true;
/// How many computers the app lets a mesh grow to. Every two of them check in with each other.
pub const MAX_MEMBERS: usize = 16;
/// Above this no agent passes, so a computer that adds many others gains nothing by it.
const MAX_OPEN: usize = 2 * MAX_MEMBERS;
/// Additions and removals over the life of a mesh. With more, it is [`Mesh::full`].
const MAX_ADDS: usize = 128;
const MAX_REMOVALS: usize = 256;
/// Computers whose off (or on) for one switch are kept. With more offs, the switch is off.
const MAX_SWITCHERS: usize = 16;
/// Records looked at in one message. A full mesh fits.
const MAX_OFFERED: usize = 8192;
/// An addition carries a certificate, a removal the computers that stay. These sizes and the
/// counts above keep a full mesh under the transport's 16 MiB message.
const MAX_ADD_BODY: usize = 8 * 1024;
const MAX_REMOVE_BODY: usize = 12 * 1024;
const MAX_BODY: usize = 4 * 1024;
const FULL: &str = "Your computers were changed too often. Start again in Settings › Devices.";
const DOMAIN: &str = "ghostex-mesh-record-v1\n";
const LINK_DOMAIN: &[u8] = b"GXMESH1-LINK\0";
const MEMBER_DOMAIN: &[u8] = b"GXMESH1-MEMBER\0";
const RECORD_DOMAIN: &[u8] = b"GXMESH1-RECORD\0";
const REMOVALS_DOMAIN: &[u8] = b"GXMESH1-REMOVALS\0";

/// A computer's place in the mesh, new each time it is let in: a hash of everything in its
/// [`Member`], so no record can change its key, certificate or address.
pub type MemberId = String;

/// A computer's Agent access switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    On,
    /// Never turned on: the mesh opens nothing, and links approved before it keep working.
    #[default]
    Unset,
    /// Turned off: no agent goes to or from this computer, on any link.
    Off,
}

impl Access {
    fn stricter(self, other: Self) -> Self {
        match (self, other) {
            (Self::Off, _) | (_, Self::Off) => Self::Off,
            (Self::Unset, _) | (_, Self::Unset) => Self::Unset,
            _ => Self::On,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub end: End,
    /// The key that computer's own Ghostex app signs changes with. A computer without the app
    /// has none and can't change the mesh.
    #[serde(default)]
    pub owner_key: Option<String>,
}

impl Member {
    pub fn id(&self) -> MemberId {
        hex(&hash(&[
            MEMBER_DOMAIN,
            self.end.server_id.as_bytes(),
            self.end.name.as_bytes(),
            self.end.address.to_string().as_bytes(),
            &self.end.certificate,
            self.owner_key.as_deref().unwrap_or_default().as_bytes(),
        ]))
    }

    fn check(&self) -> Result<()> {
        let end = &self.end;
        ensure!(
            !end.server_id.is_empty()
                && end.server_id.len() <= 64
                && end
                    .server_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                && !end.name.trim().is_empty()
                && end.name.len() <= 256
                && !end.name.chars().any(char::is_control)
                && end.certificate.len() < 2048
                && self.owner_key.as_deref().is_none_or(can_sign),
            "Invalid computer details."
        );
        ensure!(
            tailnet(end.address.ip()) && end.address.port() > 1024,
            "A computer has to be on Tailscale to connect to the others."
        );
        crate::roots(end).context("Invalid computer details.")?;
        Ok(())
    }
}

/// Tailscale's own address ranges.
pub(crate) fn tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]),
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// One thing the user clicked. `by` is the computer whose app signs it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum Record {
    /// The first computer. The mesh's id is this record's hash.
    Start { member: Member, access: Access },
    Add {
        mesh: String,
        by: MemberId,
        member: Member,
        access: Access,
    },
    Remove {
        mesh: String,
        by: MemberId,
        gone: MemberId,
        /// The computers `gone` added that stay.
        keep: Vec<MemberId>,
    },
    Switch {
        mesh: String,
        by: MemberId,
        who: MemberId,
        n: u64,
        on: bool,
        /// For an on: the ids of the offs it undoes, and one more id that stands for every
        /// removal of this computer it was signed with ([`Mesh::removals_before`]).
        after: BTreeSet<String>,
        /// Random, so nobody can name an off before it was made.
        nonce: u64,
    },
    Hub {
        mesh: String,
        by: MemberId,
        who: MemberId,
        n: u64,
    },
}

impl Record {
    /// The exact text to sign ([`Record::signing_payload`]) and send.
    pub fn body(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn signing_payload(body: &str) -> Vec<u8> {
        [DOMAIN.as_bytes(), body.as_bytes()].concat()
    }

    /// Whether it holds nothing but ids where ids belong, and no more of them than are read.
    fn tidy(&self) -> bool {
        let id = |id: &String| {
            id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        match self {
            Self::Start { .. } => true,
            Self::Add { by, .. } => id(by),
            Self::Remove { by, gone, keep, .. } => {
                id(by) && id(gone) && keep.len() <= MAX_ADDS && keep.iter().all(id)
            }
            Self::Switch {
                by, who, on, after, ..
            } => {
                id(by)
                    && id(who)
                    && (*on || after.is_empty())
                    && after.len() <= MAX_SWITCHERS + 1
                    && after.iter().all(id)
            }
            Self::Hub { by, who, .. } => id(by) && id(who),
        }
    }

    fn mesh(&self) -> Option<&str> {
        match self {
            Self::Start { .. } => None,
            Self::Add { mesh, .. }
            | Self::Remove { mesh, .. }
            | Self::Switch { mesh, .. }
            | Self::Hub { mesh, .. } => Some(mesh),
        }
    }
}

/// What an owner key signed, byte for byte, so nothing is re-encoded before it is checked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub body: String,
    pub signature: String,
}

impl Signed {
    /// The same record signed twice is one record.
    fn id(&self) -> String {
        hex(&hash(&[RECORD_DOMAIN, self.body.as_bytes()]))
    }

    fn check(&self, key: Option<&str>) -> Result<()> {
        self.verify(key, &Record::signing_payload(&self.body))
    }

    /// Whether `key` signed `payload`, which holds this body under the words for its use.
    pub(crate) fn verify(&self, key: Option<&str>, payload: &[u8]) -> Result<()> {
        let point = STANDARD
            .decode(key.context("That computer can't change your computers.")?)
            .context("Invalid signer.")?;
        let signature = STANDARD
            .decode(&self.signature)
            .context("Invalid signature.")?;
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
            .verify(payload, &signature)
            .map_err(|_| anyhow::anyhow!("The change isn't signed by its owner."))
    }
}

/// Whether `key` is the kind of owner key that signs records (an uncompressed P-256 point).
pub fn can_sign(key: &str) -> bool {
    STANDARD
        .decode(key)
        .is_ok_and(|point| point.len() == 65 && point[0] == 4)
}

/// What computers of one mesh send each other, and what is saved: the first record, then the rest.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    pub records: Vec<Signed>,
}

#[derive(Clone, PartialEq, Eq)]
struct Held {
    id: String,
    signed: Signed,
    record: Record,
}

impl Held {
    fn parse(signed: &Signed) -> Option<Self> {
        (signed.body.len() <= MAX_REMOVE_BODY && signed.signature.len() <= 128).then_some(())?;
        let record: Record = serde_json::from_str(&signed.body).ok()?;
        // A new field would make older copies refuse the record, and never hear of a removal: new
        // data needs a new kind of record.
        // Written in the one way this code writes it, so nobody can pad a record or say the same
        // thing in many: the sizes above are what a full copy can really take.
        (record.tidy() && record.body().is_ok_and(|body| body == signed.body)).then_some(())?;
        let most = match record {
            Record::Start { .. } | Record::Add { .. } => MAX_ADD_BODY,
            Record::Remove { .. } => MAX_REMOVE_BODY,
            Record::Switch { .. } | Record::Hub { .. } => MAX_BODY,
        };
        (signed.body.len() <= most).then_some(())?;
        Some(Self {
            id: signed.id(),
            record,
            signed: signed.clone(),
        })
    }
}

/// A computer that is in now.
#[derive(Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: MemberId,
    pub member: Member,
    pub access: Access,
    /// It turned its own access off, so only its own app can turn it on.
    pub off_by_itself: bool,
    /// Another computer in the mesh says it is the same one. Neither is let through.
    pub doubled: bool,
    /// Who let it in, as far as it still counts.
    pub added_by: BTreeSet<MemberId>,
}

/// The records and what they add up to. Reading one from a file or a message checks it all again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Bundle", into = "Bundle")]
pub struct Mesh {
    id: String,
    start: Held,
    held: BTreeMap<String, Held>,
    /// Whoever was ever let in, by anyone in here. It only grows.
    everyone: BTreeMap<MemberId, Member>,
    /// Those whose place still counts, removed since or not, and who let them in: an addition by
    /// a removed computer counts only when every removal of it says so.
    placed: BTreeMap<MemberId, BTreeSet<MemberId>>,
    removed: BTreeSet<MemberId>,
    full: bool,
    members: Vec<Listed>,
    hub: MemberId,
    version: [u8; 32],
    agreement: [u8; 32],
}

impl TryFrom<Bundle> for Mesh {
    type Error = anyhow::Error;
    /// A saved copy has to count in full: a damaged file may have lost a removal.
    fn try_from(bundle: Bundle) -> Result<Self> {
        let mesh = Self::open(&bundle)?;
        ensure!(
            mesh.held.len() + 1 == bundle.records.len(),
            "The saved computers are damaged."
        );
        Ok(mesh)
    }
}

impl From<Mesh> for Bundle {
    fn from(mesh: Mesh) -> Self {
        mesh.bundle()
    }
}

impl Mesh {
    /// Checks every record. Which mesh this is, is for the caller to check ([`Mesh::id`]).
    pub fn open(bundle: &Bundle) -> Result<Self> {
        let first = bundle
            .records
            .first()
            .context("The computers are missing.")?;
        let start = Held::parse(first).context("Unreadable computers.")?;
        let Record::Start { member, .. } = &start.record else {
            anyhow::bail!("Unreadable computers.");
        };
        member.check()?;
        start.signed.check(member.owner_key.as_deref())?;
        let mut mesh = Self {
            id: start.id.clone(),
            start,
            held: BTreeMap::new(),
            everyone: BTreeMap::new(),
            placed: BTreeMap::new(),
            removed: BTreeSet::new(),
            full: false,
            members: vec![],
            hub: String::new(),
            version: [0; 32],
            agreement: [0; 32],
        };
        mesh.work_out();
        mesh.merge(&Bundle {
            records: bundle.records[1..].to_vec(),
        });
        Ok(mesh)
    }

    pub fn bundle(&self) -> Bundle {
        Bundle {
            records: std::iter::once(&self.start)
                .chain(self.held.values())
                .map(|h| h.signed.clone())
                .collect(),
        }
    }

    /// The mesh's id: the hash of its first record, so nobody can make another mesh with it.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn members(&self) -> &[Listed] {
        &self.members
    }

    pub fn member(&self, id: &str) -> Option<&Listed> {
        self.members.iter().find(|m| m.id == id)
    }

    /// Too many computers to be the user's own: no agent passes until some are removed.
    pub fn crowded(&self) -> bool {
        self.members.len() > MAX_OPEN
    }

    /// Its history has no room left, so a removal could be missing: everyone is off for good.
    pub fn full(&self) -> bool {
        self.full
    }

    pub fn hub(&self) -> &str {
        &self.hub
    }

    /// Whether someone picked the hub, rather than it being whoever is there.
    pub fn hub_chosen(&self) -> bool {
        self.held
            .values()
            .any(|held| matches!(&held.record, Record::Hub { who, .. } if *who == self.hub))
    }

    /// Everyone who was removed.
    pub fn removed(&self) -> impl Iterator<Item = (&str, &Member)> {
        self.removed
            .iter()
            .filter_map(|id| Some((id.as_str(), self.everyone.get(id)?)))
    }

    /// A computer that was ever let in, also when it is out now.
    pub fn known(&self, id: &str) -> Option<&Member> {
        self.everyone.get(id)
    }

    /// Whether `id` took itself out, so nobody has to tell it.
    pub fn left_by_itself(&self, id: &str) -> bool {
        self.held.values().any(|held| {
            matches!(&held.record, Record::Remove { by, gone, .. } if by == gone && gone == id)
        })
    }

    /// Whether a computer called `server_id` was ever removed.
    pub fn was_removed(&self, server_id: &str) -> bool {
        self.removed().any(|(_, m)| m.end.server_id == server_id)
    }

    /// The signed removals of `gone`, the only thing a removed computer is still told.
    pub fn removals_of(&self, gone: &str) -> Vec<Signed> {
        self.removals(gone).map(|(h, _)| h.signed.clone()).collect()
    }

    /// Whether this copy holds `signed`, so it took effect.
    pub fn holds(&self, signed: &Signed) -> bool {
        self.held.contains_key(&signed.id())
    }

    /// Two copies with the same one hold the same records.
    pub fn version(&self) -> [u8; 32] {
        self.version
    }

    /// Two copies with the same one agree on who is in and who is out.
    pub fn agreement(&self) -> [u8; 32] {
        self.agreement
    }

    /// The computer `server_id` in this mesh, when `key` is its app's owner key.
    pub fn signer(&self, server_id: &str, key: &str) -> Option<&str> {
        self.members
            .iter()
            .find(|m| {
                m.member.end.server_id == server_id && m.member.owner_key.as_deref() == Some(key)
            })
            .map(|m| m.id.as_str())
    }

    /// Takes in what another computer or the app sent. Records nobody in this mesh signed are
    /// dropped. Returns whether anything changed.
    pub fn merge(&mut self, offered: &Bundle) -> bool {
        if self.full {
            return false;
        }
        let mut fresh = BTreeMap::new();
        for held in offered
            .records
            .iter()
            .take(MAX_OFFERED)
            .filter_map(Held::parse)
        {
            if held.record.mesh() == Some(&self.id) && !self.held.contains_key(&held.id) {
                fresh.insert(held.id.clone(), held);
            }
        }
        if fresh.is_empty() {
            return false;
        }
        let before = self.version;
        self.take(fresh.into_values().collect(), true);
        self.version != before
    }

    /// Adds `fresh` records. Those here already were checked when they came in.
    fn take(&mut self, fresh: Vec<Held>, check: bool) {
        let mut adds: BTreeMap<&str, Vec<&Held>> = BTreeMap::new();
        for held in &fresh {
            if let Record::Add { by, .. } = &held.record {
                adds.entry(by).or_default().push(held);
            }
        }
        // Whose signature counts grows with each addition, so walk from those already known.
        let mut kept: BTreeMap<(MemberId, MemberId, Access), String> = BTreeMap::new();
        for held in self.held.values() {
            if let Record::Add {
                by, member, access, ..
            } = &held.record
            {
                kept.insert((by.clone(), member.id(), *access), held.id.clone());
            }
        }
        let mut walk: Vec<MemberId> = self.everyone.keys().cloned().collect();
        while let Some(by) = walk.pop() {
            let key = self.everyone[&by].owner_key.clone();
            for held in adds.remove(by.as_str()).unwrap_or_default() {
                let Record::Add { member, access, .. } = &held.record else {
                    continue;
                };
                let place = (by.clone(), member.id(), *access);
                // The same addition written differently is one: every copy keeps the same.
                let old = kept.get(&place).cloned();
                if old
                    .as_ref()
                    .map_or(kept.len() > MAX_ADDS, |old| old < &held.id)
                    || member.check().is_err()
                    || (check && held.signed.check(key.as_deref()).is_err())
                {
                    continue;
                }
                if let Some(old) = old {
                    self.held.remove(&old);
                }
                let id = place.1.clone();
                if self.everyone.insert(id.clone(), member.clone()).is_none() {
                    walk.push(id);
                }
                kept.insert(place, held.id.clone());
                self.held.insert(held.id.clone(), held.clone());
            }
        }
        let mut removals = self.count_removals();
        for held in fresh {
            let (by, about) = match &held.record {
                Record::Remove { by, gone, .. } => (by, gone),
                Record::Switch { by, who, .. } | Record::Hub { by, who, .. } => (by, who),
                _ => continue,
            };
            let Some(signer) = self.everyone.get(by) else {
                continue;
            };
            let removal = matches!(held.record, Record::Remove { .. });
            if self.everyone.contains_key(about)
                && (!removal || removals <= MAX_REMOVALS)
                && (!check || held.signed.check(signer.owner_key.as_deref()).is_ok())
            {
                removals += usize::from(removal);
                self.held.insert(held.id.clone(), held);
            }
        }
        self.full = kept.len() > MAX_ADDS || removals > MAX_REMOVALS;
        self.tidy();
        self.work_out();
    }

    fn count_removals(&self) -> usize {
        let removal = |held: &&Held| matches!(held.record, Record::Remove { .. });
        self.held.values().filter(removal).count()
    }

    fn removals<'a>(
        &'a self,
        gone: &'a str,
    ) -> impl Iterator<Item = (&'a Held, &'a [MemberId])> + 'a {
        self.held
            .values()
            .filter_map(move |held| match &held.record {
                Record::Remove { gone: g, keep, .. } if g == gone => Some((held, keep.as_slice())),
                _ => None,
            })
    }

    /// Drops switches and hub choices that others replaced, or that a removal ended. Whether one
    /// goes depends only on what no copy ever drops or on a newer one of its kind.
    fn tidy(&mut self) {
        let removed: BTreeSet<&str> = self
            .held
            .values()
            .filter_map(|held| match &held.record {
                Record::Remove { gone, .. } => Some(gone.as_str()),
                _ => None,
            })
            .collect();
        let mut drop: BTreeSet<String> = BTreeSet::new();
        let mut switches: BTreeMap<(&str, bool, &str), (u64, &str)> = BTreeMap::new();
        let mut hubs: BTreeMap<&str, (u64, &str)> = BTreeMap::new();
        for (id, held) in &self.held {
            match &held.record {
                // Nobody turns a computer on after leaving. Turning one off still counts.
                Record::Switch { by, who, on, .. }
                    if removed.contains(who.as_str()) || (*on && removed.contains(by.as_str())) =>
                {
                    drop.insert(id.clone());
                }
                Record::Switch { by, who, n, on, .. } => {
                    newest(&mut switches, (who, *on, by), *n, id, &mut drop);
                }
                Record::Hub { by, n, .. } => newest(&mut hubs, by, *n, id, &mut drop),
                _ => {}
            }
        }
        let mut switchers: BTreeMap<(&str, bool), usize> = BTreeMap::new();
        for ((who, on, _), (_, id)) in &switches {
            let count = switchers.entry((who, *on)).or_default();
            *count += 1;
            // One more than is read, to remember that there were too many.
            if *count > MAX_SWITCHERS + 1 {
                drop.insert((*id).to_owned());
            }
        }
        self.held.retain(|id, _| !drop.contains(id));
    }

    fn work_out(&mut self) {
        let Record::Start { member, access } = &self.start.record else {
            unreachable!("checked when it was opened");
        };
        let founder = member.id();
        self.everyone.insert(founder.clone(), member.clone());
        let mut keeps: BTreeMap<&str, Vec<&[MemberId]>> = BTreeMap::new();
        let mut adds: BTreeMap<&str, Vec<MemberId>> = BTreeMap::new();
        // The strictest of what was said when it was added, also by one whose word is gone.
        let mut start = BTreeMap::from([(founder.clone(), *access)]);
        for held in self.held.values() {
            match &held.record {
                Record::Remove { gone, keep, .. } => keeps.entry(gone).or_default().push(keep),
                Record::Add {
                    by, member, access, ..
                } => {
                    let id = member.id();
                    start
                        .entry(id.clone())
                        .and_modify(|a: &mut Access| *a = a.stricter(*access))
                        .or_insert(*access);
                    adds.entry(by).or_default().push(id);
                }
                _ => {}
            }
        }
        let counts = |by: &str, added: &MemberId| {
            keeps
                .get(by)
                .is_none_or(|all| all.iter().all(|keep| keep.contains(added)))
        };
        let mut placed = BTreeMap::from([(founder.clone(), BTreeSet::new())]);
        let mut walk = vec![founder.clone()];
        while let Some(by) = walk.pop() {
            for added in adds.remove(by.as_str()).unwrap_or_default() {
                if !counts(&by, &added) {
                    continue;
                }
                placed
                    .entry(added.clone())
                    .or_insert_with(|| {
                        walk.push(added);
                        BTreeSet::new()
                    })
                    .insert(by.clone());
            }
        }
        let removed: BTreeSet<MemberId> = keeps.keys().map(|id| (*id).to_owned()).collect();
        let current: BTreeSet<&MemberId> =
            placed.keys().filter(|id| !removed.contains(*id)).collect();
        let mut called: BTreeMap<&str, usize> = BTreeMap::new();
        for id in &current {
            *called.entry(&self.everyone[*id].end.server_id).or_default() += 1;
        }
        let members: Vec<Listed> = current
            .iter()
            .map(|id| {
                let member = self.everyone[*id].clone();
                let (access, off_by_itself) = if self.full {
                    (Access::Off, false)
                } else {
                    self.switch_of(id, start[*id], &current, &placed[*id])
                };
                Listed {
                    id: (*id).clone(),
                    access,
                    off_by_itself,
                    doubled: called[member.end.server_id.as_str()] > 1,
                    added_by: placed[*id].clone(),
                    member,
                }
            })
            .collect();
        let hub = self
            .held
            .values()
            .filter_map(|held| match &held.record {
                Record::Hub { by, who, n, .. } if current.contains(by) && current.contains(who) => {
                    Some((*n, &held.id, who))
                }
                _ => None,
            })
            .max()
            .map(|(_, _, who)| who.clone())
            .or_else(|| current.contains(&founder).then(|| founder.clone()))
            .or_else(|| current.first().map(|id| (*id).clone()))
            .unwrap_or_default();
        let mut parts: Vec<&[u8]> = vec![self.id.as_bytes()];
        parts.extend(self.held.keys().map(|id| id.as_bytes()));
        // Full copies may hold different records and still all say the same.
        let full = hash(&[self.id.as_bytes(), b"full"]);
        let version = if self.full { full } else { hash(&parts) };
        let mut parts: Vec<&[u8]> = vec![self.id.as_bytes()];
        parts.extend(current.iter().map(|id| id.as_bytes()));
        parts.push(b"out");
        parts.extend(removed.iter().map(|id| id.as_bytes()));
        let agreement = if self.full { full } else { hash(&parts) };
        self.version = version;
        self.agreement = agreement;
        self.members = members;
        self.hub = hub;
        self.removed = removed;
        self.placed = placed;
    }

    /// The id that stands for every removal so far of the computer that is now in place `who`, and
    /// whether whoever let it in signed them all, so knew of them. None when it never was removed.
    fn removals_before(&self, who: &str, added_by: &BTreeSet<MemberId>) -> Option<(String, bool)> {
        let server = &self.everyone.get(who)?.end.server_id;
        let (mut parts, mut knew) = (vec![REMOVALS_DOMAIN], true);
        for held in self.held.values() {
            if let Record::Remove { by, gone, .. } = &held.record {
                let same = |m: &Member| m.end.server_id == *server;
                if gone != who && self.everyone.get(gone).is_some_and(same) {
                    parts.push(held.id.as_bytes());
                    knew &= added_by.contains(by);
                }
            }
        }
        (parts.len() > 1).then(|| (hex(&hash(&parts)), knew))
    }

    /// `who`'s switch, and whether it turned itself off.
    fn switch_of(
        &self,
        who: &str,
        start: Access,
        current: &BTreeSet<&MemberId>,
        added_by: &BTreeSet<MemberId>,
    ) -> (Access, bool) {
        let (mut offs, mut ons) = (vec![], vec![]);
        for held in self.held.values() {
            if let Record::Switch {
                by,
                who: w,
                on,
                after,
                ..
            } = &held.record
            {
                if w == who && !on {
                    offs.push((by, &held.id));
                } else if w == who && current.contains(by) {
                    // An on from a computer that is out, or was never in, turns nothing on.
                    ons.push((by, after));
                }
            }
        }
        let undone = |(by, id): &(&MemberId, &String)| {
            ons.iter().any(|(on_by, after)| {
                (by.as_str() != who || on_by.as_str() == who) && after.contains(*id)
            })
        };
        let left: Vec<_> = offs.iter().filter(|off| !undone(off)).collect();
        if !left.is_empty() || offs.len() > MAX_SWITCHERS {
            return (Access::Off, left.iter().any(|(by, _)| by.as_str() == who));
        }
        // Off until somebody says that they know it was removed. That is no off of its own.
        if let Some((removals, false)) = self.removals_before(who, added_by) {
            if !ons.iter().any(|(_, after)| after.contains(&removals)) {
                return (Access::Off, false);
            }
        }
        (if ons.is_empty() { start } else { Access::On }, false)
    }

    /// The first record of a new mesh.
    pub fn start(member: Member, access: Access) -> Record {
        Record::Start { member, access }
    }

    /// Lets `member` in. One that is in already, or was, gets a new place and loses the old one.
    pub fn add(&self, by: &str, member: Member, on: bool, now_ms: u64) -> Result<Vec<Record>> {
        ensure!(!self.full, FULL);
        member.check()?;
        let server = member.end.server_id.clone();
        ensure!(
            self.member(by)
                .is_some_and(|m| m.member.end.server_id != server),
            "This computer is already connected to the others."
        );
        let now: Vec<_> = self
            .members
            .iter()
            .filter(|m| m.member.end.server_id == server)
            .collect();
        let was_shut = if now.is_empty() {
            self.was_removed(&server)
        } else {
            now.iter().any(|m| m.access == Access::Off)
        };
        let mut records = vec![];
        if !now.is_empty() {
            let old: Vec<_> = now.iter().map(|m| m.id.as_str()).collect();
            records = self.remove_all(by, &old, now_ms)?;
        }
        ensure!(
            self.members.len() < MAX_MEMBERS || !records.is_empty(),
            "Up to {MAX_MEMBERS} computers can be connected."
        );
        let additions = |h: &&Held| matches!(h.record, Record::Add { .. });
        ensure!(
            self.held.values().filter(additions).count() < MAX_ADDS,
            "{MAX_ADDS} computers were connected over time and there is no room for more. To connect another, take each one out and connect them again."
        );
        let place = member.id();
        records.push(Record::Add {
            mesh: self.id.clone(),
            by: by.to_owned(),
            member,
            access: match (on, was_shut) {
                (true, _) => Access::On,
                // Its older links were shut. Letting it back in with access off keeps them shut.
                (false, true) => Access::Off,
                (false, false) => Access::Unset,
            },
        });
        // It was removed before: an on says that this is known and meant.
        let mut after = self.clone();
        after.preview(&records)?;
        let shut = after.member(&place).is_some_and(|m| m.access != Access::On);
        if on && shut && !after.full {
            records.push(after.switch(by, &place, true, now_ms)?);
        }
        Ok(records)
    }

    /// Takes the computer in place `gone` out. The computers it let in, and the switches it
    /// turned on, stay as the user sees them now: `by` signs those switches again. A computer that
    /// takes itself out can't, since nothing it turned on counts once it is gone, so they go off.
    pub fn remove(&self, by: &str, gone: &str, now_ms: u64) -> Result<Vec<Record>> {
        self.remove_all(by, &[gone], now_ms)
    }

    fn remove_all(&self, by: &str, gone: &[&str], now_ms: u64) -> Result<Vec<Record>> {
        ensure!(!self.full, FULL);
        ensure!(
            self.member(by).is_some(),
            "This computer isn't connected to the others."
        );
        let mut after = self.clone();
        let matter = self.still_matter();
        let mut records = vec![];
        for gone in self
            .members
            .iter()
            .filter(|m| gone.contains(&m.id.as_str()))
        {
            // With too many computers in, what this one added goes with it.
            let keep = self
                .placed
                .iter()
                .filter(|(id, by)| by.contains(&gone.id) && !self.crowded() && matter.contains(*id))
                .map(|(id, _)| id.clone())
                .collect();
            records.push(Record::Remove {
                mesh: self.id.clone(),
                by: by.to_owned(),
                gone: gone.id.clone(),
                keep,
            });
        }
        ensure!(
            !records.is_empty(),
            "That computer isn't connected to the others."
        );
        after.preview(&records)?;
        if after.member(by).is_some() && !after.full {
            for member in &after.members.clone() {
                let was = self.member(&member.id).map(|m| m.access);
                if was == Some(Access::On) && member.access != Access::On {
                    records.push(after.switch(by, &member.id, true, now_ms)?);
                }
            }
        }
        Ok(records)
    }

    /// Those who are in, and those who let one in that is.
    fn still_matter(&self) -> BTreeSet<MemberId> {
        let mut seen = BTreeSet::new();
        let mut walk: Vec<&MemberId> = self.members.iter().map(|m| &m.id).collect();
        while let Some(next) = walk.pop() {
            if seen.insert(next.clone()) {
                walk.extend(self.placed.get(next).into_iter().flatten());
            }
        }
        seen
    }

    /// `now_ms` keeps a computer that lost its copy from repeating a number it used.
    pub fn switch(&self, by: &str, who: &str, on: bool, now_ms: u64) -> Result<Record> {
        ensure!(!self.full, FULL);
        ensure!(
            self.member(by).is_some(),
            "This computer isn't connected to the others."
        );
        let member = self
            .member(who)
            .context("That computer isn't connected to the others.")?;
        ensure!(
            !on || !member.off_by_itself || by == who,
            "{} turned its own Agent access off. Turn it on there.",
            member.member.end.name
        );
        let mut after = BTreeSet::new();
        let mut last = 0;
        for held in self.held.values() {
            if let Record::Switch {
                by: b,
                who: w,
                n,
                on: was_on,
                ..
            } = &held.record
            {
                if w == who {
                    if !was_on {
                        after.insert(held.id.clone());
                    }
                    if b == by {
                        last = last.max(*n);
                    }
                }
            }
        }
        ensure!(
            !on || after.len() <= MAX_SWITCHERS,
            "Take this computer out and connect it again to turn its access on."
        );
        if on {
            let removals = self.removals_before(who, &member.added_by);
            after.extend(removals.map(|(id, _)| id));
        }
        Ok(Record::Switch {
            mesh: self.id.clone(),
            by: by.to_owned(),
            who: who.to_owned(),
            n: last.saturating_add(1).max(now_ms),
            on,
            after: if on { after } else { BTreeSet::new() },
            nonce: ring::rand::generate(&ring::rand::SystemRandom::new())
                .map(|random| u64::from_be_bytes(random.expose()))
                .map_err(|_| anyhow::anyhow!("Try again."))?,
        })
    }

    pub fn use_hub(&self, by: &str, who: &str, now_ms: u64) -> Result<Record> {
        ensure!(!self.full, FULL);
        ensure!(
            self.member(by).is_some(),
            "This computer isn't connected to the others."
        );
        ensure!(
            self.member(who).is_some(),
            "That computer isn't connected to the others."
        );
        let last = self
            .held
            .values()
            .filter_map(|held| match &held.record {
                Record::Hub { n, .. } => Some(*n),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        Ok(Record::Hub {
            mesh: self.id.clone(),
            by: by.to_owned(),
            who: who.to_owned(),
            n: last.saturating_add(1).max(now_ms),
        })
    }

    /// What this copy looks like once `records` are signed.
    pub fn preview(&mut self, records: &[Record]) -> Result<()> {
        let fresh = records
            .iter()
            .map(|record| {
                Held::parse(&Signed {
                    body: record.body()?,
                    signature: String::new(),
                })
                .context("The change is too large.")
            })
            .collect::<Result<Vec<_>>>()?;
        self.take(fresh, false);
        Ok(())
    }

    /// The link between two computers that were ever let in, and whether the hub can stand in
    /// for it. Both sides work it out from the records, so nothing about it is sent or approved.
    pub fn link(&self, a: &str, b: &str) -> Option<(Pair, bool)> {
        let (first, second) = if a <= b { (a, b) } else { (b, a) };
        let ends = [
            self.everyone.get(first)?.end.clone(),
            self.everyone.get(second)?.end.clone(),
        ];
        let hub = self
            .member(&self.hub)
            .filter(|h| h.id != a && h.id != b)
            .map(|h| h.member.end.address);
        let pair = Pair {
            id: hash(&[
                LINK_DOMAIN,
                self.id.as_bytes(),
                first.as_bytes(),
                second.as_bytes(),
            ]),
            ends,
            hub: hub.unwrap_or(NO_HUB),
        };
        Some((pair, hub.is_some()))
    }
}

/// Keeps the newest record of `slot`; on a tie the one with the smaller id, which came first.
fn newest<'a, K: Ord>(
    slots: &mut BTreeMap<K, (u64, &'a str)>,
    slot: K,
    n: u64,
    id: &'a str,
    drop: &mut BTreeSet<String>,
) {
    match slots.get_mut(&slot) {
        Some(best) if n > best.0 => {
            drop.insert(best.1.to_owned());
            *best = (n, id);
        }
        Some(_) => {
            drop.insert(id.to_owned());
        }
        None => {
            slots.insert(slot, (n, id));
        }
    }
}

/// No hub: the transport never treats this as an address it may hear from.
const NO_HUB: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);

pub(crate) fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut context = digest::Context::new(&digest::SHA256);
    for part in parts {
        context.update(&(part.len() as u64).to_be_bytes());
        context.update(part);
    }
    context
        .finish()
        .as_ref()
        .try_into()
        .expect("SHA-256 is 32 bytes")
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub(crate) mod tests;
