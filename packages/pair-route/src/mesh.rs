//! The mesh: one signed list of the user's computers. Every two computers on it get a link of
//! their own over the pair transport, so a new computer is approved once instead of pair by pair.
//!
//! CDXC:RemotePairing 2026-12-22 DECISION:
//! User (W720 "like a mesh where pcs get added to this mesh"; Q2198 to Q2200): one approval puts a
//! computer in the mesh and links it with every other computer; the user picks the mesh hub, and
//! Ghostex only offers to move it; removing a computer ends its access on every computer.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! A list is only accepted when the owner key of a computer already on it signed it. gxserver holds
//! no such key (the desktop app keeps it in the OS key store), so a program that takes over one
//! gxserver can't add a computer. Every copy works out who is in by replaying the signed lists it
//! holds in one fixed order. Removals sit beside the lists, are never forgotten and always win, so
//! two changes made while computers were apart can lose an addition, never a removal or an off
//! switch. A removal names the lists of the removed computer its signer had seen; anything else
//! that computer signed, and whatever was built on it, stops counting.
use crate::{End, Pair};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ring::{
    digest,
    signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, net::SocketAddr};

/// How many computers one mesh holds. Every two of them check in with each other.
pub const MAX_MEMBERS: usize = 16;
/// Signed lists kept so a computer that was away can follow the changes it missed. Above this,
/// lists the others don't need are dropped.
const KEEP_LOG: usize = 64;
const MAX_LOG: usize = 256;
/// A mesh with this many removals opens nothing: it can't be trusted to hold the next one.
const MAX_REMOVALS: usize = 512;
const MAX_BODY: usize = 64 * 1024;
const ROSTER_DOMAIN: &str = "ghostex-mesh-list-v1\n";
const REMOVAL_DOMAIN: &str = "ghostex-mesh-removal-v1\n";
const LINK_DOMAIN: &[u8] = b"GXMESH1-LINK\0";

pub type Id = [u8; 32];

/// A computer's Agent access switch in one list. The highest `turn` in the replayed lists counts,
/// and off wins a tie, so a list signed without knowing about an off switch can't undo it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    pub turn: u64,
    pub on: bool,
}

impl Switch {
    fn rank(self) -> (u64, bool) {
        (self.turn, !self.on)
    }
}

impl From<Switch> for Access {
    fn from(switch: Switch) -> Self {
        match switch {
            Switch { turn: 0, .. } => Self::Unset,
            Switch { on: true, .. } => Self::On,
            Switch { on: false, .. } => Self::Off,
        }
    }
}

/// What a computer's [`Switch`] means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    /// Never turned on: the mesh opens nothing, and links approved before it keep working.
    #[default]
    Unset,
    On,
    /// Turned off: no agent goes to or from this computer, on any link.
    Off,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub end: End,
    /// The key that computer's own Ghostex app signs changes with. A computer without the app
    /// has none and can't change the list.
    #[serde(default)]
    pub owner_key: Option<String>,
    #[serde(default)]
    pub access: Switch,
}

impl Member {
    pub fn fingerprint(&self) -> Id {
        fingerprint(&self.end)
    }
}

/// A computer's identity in the mesh: a new certificate each time it is let in.
pub fn fingerprint(end: &End) -> Id {
    hash(&[&end.certificate])
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Roster {
    pub mesh: Id,
    pub epoch: u64,
    /// The server id of the computer that passes encrypted traffic on when two can't connect.
    pub hub: String,
    pub members: Vec<Member>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Removal {
    pub mesh: Id,
    pub end: End,
    /// The lists of the removed computer that keep counting (see the module comment).
    #[serde(default)]
    pub seen: Vec<Id>,
}

/// What an owner key signed, byte for byte, so nothing is re-encoded before it is checked.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub body: String,
    pub signer: String,
    pub signature: String,
}

/// What computers of one mesh send each other: signed lists, oldest first, and signed removals.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    pub log: Vec<Signed>,
    pub removals: Vec<Signed>,
}

/// One computer's checked copy.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mesh {
    bundle: Bundle,
}

fn hash(parts: &[&[u8]]) -> Id {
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

/// Whether `key` is the kind of owner key that signs lists (an uncompressed P-256 point).
pub fn can_sign(key: &str) -> bool {
    STANDARD
        .decode(key)
        .is_ok_and(|point| point.len() == 65 && point[0] == 4)
}

impl Roster {
    /// The first list of a new mesh. The computer that starts it is its hub.
    pub fn start(mesh: Id, first: Member) -> Self {
        Self {
            mesh,
            epoch: 1,
            hub: first.end.server_id.clone(),
            members: vec![first],
        }
    }

    fn next(&self) -> Result<Self> {
        let mut next = self.clone();
        next.epoch = self
            .epoch
            .checked_add(1)
            .context("This mesh can't change any more.")?;
        Ok(next)
    }

    pub fn with_member(&self, member: Member) -> Result<Self> {
        ensure!(
            self.members.len() < MAX_MEMBERS,
            "A mesh holds up to {MAX_MEMBERS} computers."
        );
        ensure!(
            self.member(&member.end.server_id).is_none(),
            "That computer is already in the mesh."
        );
        let mut next = self.next()?;
        next.members.push(member);
        next.validate()?;
        Ok(next)
    }

    /// The list without `server_id`. When it was the hub, `new_hub` takes over.
    pub fn without_member(&self, server_id: &str, new_hub: &str) -> Result<Self> {
        ensure!(
            self.member(server_id).is_some(),
            "That computer isn't in the mesh."
        );
        let mut next = self.next()?;
        next.members.retain(|m| m.end.server_id != server_id);
        if next.hub == server_id {
            next.hub = new_hub.to_owned();
        }
        next.validate()?;
        Ok(next)
    }

    pub fn with_hub(&self, server_id: &str) -> Result<Self> {
        let mut next = self.next()?;
        next.hub = server_id.to_owned();
        next.validate()?;
        Ok(next)
    }

    pub fn with_access(&self, server_id: &str, on: bool) -> Result<Self> {
        let mut next = self.next()?;
        let access = &mut next
            .members
            .iter_mut()
            .find(|m| m.end.server_id == server_id)
            .context("That computer isn't in the mesh.")?
            .access;
        *access = Switch {
            turn: access.turn.saturating_add(1),
            on,
        };
        Ok(next)
    }

    pub fn member(&self, server_id: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.end.server_id == server_id)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.epoch > 0 && !self.members.is_empty() && self.members.len() <= MAX_MEMBERS,
            "Invalid mesh list."
        );
        ensure!(
            self.member(&self.hub).is_some(),
            "The hub has to be a computer in the mesh."
        );
        let mut ids = BTreeSet::new();
        let mut addresses = BTreeSet::new();
        let mut certificates = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for member in &self.members {
            check_end(&member.end)?;
            ensure!(
                ids.insert(&member.end.server_id)
                    && addresses.insert(member.end.address)
                    && certificates.insert(&member.end.certificate),
                "A computer is on the list twice."
            );
            if let Some(key) = &member.owner_key {
                ensure!(can_sign(key) && keys.insert(key), "Invalid mesh owner key.");
            }
        }
        Ok(())
    }

    pub fn signing_payload(body: &str) -> Vec<u8> {
        [ROSTER_DOMAIN.as_bytes(), body.as_bytes()].concat()
    }

    /// The exact text to sign and send.
    pub fn body(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

impl Removal {
    pub fn signing_payload(body: &str) -> Vec<u8> {
        [REMOVAL_DOMAIN.as_bytes(), body.as_bytes()].concat()
    }

    pub fn body(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

fn check_end(end: &End) -> Result<()> {
    ensure!(
        !end.server_id.is_empty()
            && end.server_id.len() <= 64
            && !end.name.trim().is_empty()
            && end.name.len() <= 256
            && !end.name.chars().any(char::is_control)
            && end.certificate.len() < 2048,
        "Invalid computer details."
    );
    crate::roots(end).context("Invalid computer details.")?;
    Ok(())
}

/// Which list this is: what it says and who signed it.
pub fn list_id(body: &str, signer: &str) -> Id {
    hash(&[body.as_bytes(), signer.as_bytes()])
}

impl Signed {
    fn id(&self) -> Id {
        list_id(&self.body, &self.signer)
    }

    fn check(&self, payload: &[u8]) -> Result<()> {
        ensure!(self.body.len() <= MAX_BODY, "Mesh list too large.");
        let point = STANDARD.decode(&self.signer).context("Invalid signer.")?;
        let signature = STANDARD
            .decode(&self.signature)
            .context("Invalid signature.")?;
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
            .verify(payload, &signature)
            .map_err(|_| anyhow::anyhow!("The mesh list isn't signed by its owner."))
    }

    fn roster(&self) -> Result<Roster> {
        self.check(&Roster::signing_payload(&self.body))?;
        let roster: Roster = serde_json::from_str(&self.body).context("Invalid mesh list.")?;
        roster.validate()?;
        Ok(roster)
    }

    /// The removal this carries, once its signature checks out (who signed is the caller's check).
    fn removal(&self) -> Result<Removal> {
        self.check(&Removal::signing_payload(&self.body))?;
        let removal: Removal = serde_json::from_str(&self.body).context("Invalid mesh removal.")?;
        check_end(&removal.end)?;
        Ok(removal)
    }
}

fn removed_can_grow(kept: &[Step], waiting: &[(&Signed, Removal)]) -> bool {
    waiting.iter().any(|(signed, _)| {
        kept.iter()
            .flat_map(|s| &s.roster.members)
            .any(|m| m.owner_key.as_ref() == Some(&signed.signer))
    })
}

/// How an exchange changed this computer's copy.
#[derive(Default)]
pub struct Changes {
    pub changed: bool,
    pub removed: Vec<End>,
}

/// A list whose signature was checked.
#[derive(Clone)]
struct Step {
    signed: Signed,
    id: Id,
    roster: Roster,
}

impl Step {
    fn check(signed: &Signed) -> Result<Self> {
        Ok(Self {
            roster: signed.roster()?,
            ..Self::parse(signed)
        })
    }

    /// Reads a list from this computer's own checked copy.
    fn parse(signed: &Signed) -> Self {
        Self {
            signed: signed.clone(),
            id: signed.id(),
            roster: serde_json::from_str(&signed.body).unwrap_or(Roster {
                mesh: Id::default(),
                epoch: 0,
                hub: String::new(),
                members: vec![],
            }),
        }
    }

    fn order(&self) -> (u64, Id) {
        (self.roster.epoch, self.id)
    }
}

/// Every removal, as fingerprint and the lists of that computer that still count.
struct Removed(Vec<(Id, BTreeSet<Id>)>);

impl Removed {
    fn read(removals: &[Signed]) -> Self {
        Self(
            removals
                .iter()
                .filter_map(|s| serde_json::from_str::<Removal>(&s.body).ok())
                .map(|r| (fingerprint(&r.end), r.seen.into_iter().collect()))
                .collect(),
        )
    }

    fn contains(&self, member: &Member) -> bool {
        let wanted = member.fingerprint();
        self.0.iter().any(|(gone, _)| gone == &wanted)
    }

    /// Whether `step` may follow `previous`: signed by a computer on that list that is still in,
    /// or by one that was removed later by someone who had already seen this list.
    fn allows(&self, previous: &Roster, step: &Step) -> bool {
        previous
            .members
            .iter()
            .filter(|m| m.owner_key.as_ref() == Some(&step.signed.signer))
            .any(|m| {
                let wanted = m.fingerprint();
                self.0
                    .iter()
                    .filter(|(gone, _)| gone == &wanted)
                    .all(|(_, seen)| seen.contains(&step.id))
            })
    }
}

/// Walks the lists in their fixed order from `anchor`, the one this computer's owner accepted,
/// and keeps those a computer on the list before them could sign.
fn replay(anchor: &Step, steps: &[Step], removed: &Removed) -> Vec<Step> {
    let mut kept = vec![anchor.clone()];
    for step in steps {
        let last = kept.last().expect("starts with the anchor");
        if step.order() > last.order() && removed.allows(&last.roster, step) {
            kept.push(step.clone());
        }
    }
    let mut i = 1;
    while kept.len() > KEEP_LOG && i + 1 < kept.len() {
        let needed = !removed.allows(&kept[i - 1].roster, &kept[i + 1])
            || kept[i].roster.members.iter().any(|m| {
                !kept[i + 1..].iter().any(|later| {
                    later
                        .roster
                        .members
                        .iter()
                        .any(|l| l.end == m.end && l.access.rank() >= m.access.rank())
                })
            });
        if needed {
            i += 1;
        } else {
            kept.remove(i);
        }
    }
    kept
}

impl Mesh {
    /// Joins on this computer's owner's word: `bundle`'s newest list and its removals are trusted
    /// as they are, and the owner keys on that list are the only ones that can change it from now
    /// on. Only the owner's approval on this computer may call this.
    pub fn join(bundle: &Bundle, me: &End) -> Result<Self> {
        let newest = bundle.log.last().context("The mesh list is missing.")?;
        let roster = newest.roster()?;
        ensure!(
            roster
                .members
                .iter()
                .any(|m| m.owner_key.as_ref() == Some(&newest.signer)),
            "The mesh list isn't signed by its owner."
        );
        let mesh = Self {
            bundle: Bundle {
                log: vec![newest.clone()],
                removals: bundle.removals.clone(),
            },
        };
        mesh.verify()?;
        ensure!(
            mesh.members().iter().any(|m| &m.end == me),
            "This approval is for a different computer."
        );
        Ok(mesh)
    }

    /// Checks a saved copy again, so a damaged or edited file opens nothing.
    pub fn verify(&self) -> Result<()> {
        ensure!(
            !self.bundle.log.is_empty()
                && self.bundle.log.len() <= MAX_LOG
                && self.bundle.removals.len() <= MAX_REMOVALS,
            "The mesh list is missing or too long."
        );
        let mut steps = vec![];
        for signed in &self.bundle.log {
            steps.push(Step::check(signed)?);
        }
        let mesh = steps[0].roster.mesh;
        ensure!(
            steps.iter().all(|s| s.roster.mesh == mesh),
            "Mixed mesh lists."
        );
        for signed in &self.bundle.removals {
            ensure!(signed.removal()?.mesh == mesh, "Mixed mesh lists.");
        }
        let removed = Removed::read(&self.bundle.removals);
        ensure!(
            replay(&steps[0], &steps[1..], &removed).len() == steps.len(),
            "The mesh list doesn't add up."
        );
        Ok(())
    }

    pub fn bundle(&self) -> &Bundle {
        &self.bundle
    }

    /// The newest list as it was signed, with every Agent access switch as it stands now.
    /// [`Mesh::members`] is who is in. Build the next change on this.
    pub fn roster(&self) -> Roster {
        let steps: Vec<_> = self.bundle.log.iter().map(Step::parse).collect();
        let mut head = steps
            .last()
            .expect("a mesh always has a list")
            .roster
            .clone();
        for member in &mut head.members {
            for earlier in steps.iter().flat_map(|s| &s.roster.members) {
                if earlier.end == member.end && earlier.access.rank() > member.access.rank() {
                    member.access = earlier.access;
                }
            }
        }
        head
    }

    fn removed(&self) -> Removed {
        Removed::read(&self.bundle.removals)
    }

    /// Nobody belongs when the only list left was signed by a computer removed since, or when
    /// there is no room for another removal.
    fn unusable(&self) -> bool {
        let log = &self.bundle.log;
        self.bundle.removals.len() >= MAX_REMOVALS
            || (log.len() == 1 && {
                let only = Step::parse(&log[0]);
                !self.removed().allows(&only.roster, &only)
            })
    }

    /// Who is in the mesh now: the newest list without anyone removed.
    pub fn members(&self) -> Vec<Member> {
        if self.unusable() {
            return vec![];
        }
        let removed = self.removed();
        let mut members = self.roster().members;
        members.retain(|m| !removed.contains(m));
        members
    }

    /// The list to build the next change on: [`Mesh::roster`] without anyone removed.
    pub fn current(&self) -> Result<Roster> {
        let mut roster = self.roster();
        roster.members = self.members();
        ensure!(
            !roster.members.is_empty(),
            "This mesh has no computers left."
        );
        Ok(roster)
    }

    pub fn member(&self, server_id: &str) -> Option<Member> {
        self.members()
            .into_iter()
            .find(|m| m.end.server_id == server_id)
    }

    pub fn may_sign(&self, key: &str) -> bool {
        self.members()
            .iter()
            .any(|m| m.owner_key.as_deref() == Some(key))
    }

    /// Which list two computers have to share to agree on who is in.
    pub fn agreement(&self) -> Id {
        let mut removed: Vec<_> = self.removed().0.into_iter().map(|(id, _)| id).collect();
        removed.sort();
        let head = self.bundle.log.last().expect("a mesh always has a list");
        let mut parts = vec![head.id()];
        parts.extend(removed);
        hash(&parts.iter().map(|p| p.as_slice()).collect::<Vec<_>>())
    }

    /// [`Mesh::agreement`] and the Agent access switches: when two copies differ here, they have
    /// something to tell each other.
    pub fn version(&self) -> Id {
        let switches = self
            .roster()
            .members
            .iter()
            .map(|m| format!("{}:{}:{}", m.end.server_id, m.access.turn, m.access.on))
            .collect::<Vec<_>>()
            .join("\n");
        hash(&[&self.agreement(), switches.as_bytes()])
    }

    pub fn removed_ends(&self) -> Vec<End> {
        self.bundle
            .removals
            .iter()
            .filter_map(|s| serde_json::from_str::<Removal>(&s.body).ok())
            .map(|r| r.end)
            .collect()
    }

    pub fn is_removed(&self, end: &End) -> bool {
        let wanted = fingerprint(end);
        self.removed_ends()
            .iter()
            .any(|gone| fingerprint(gone) == wanted)
    }

    /// The signed removal of `end`, the only thing a removed computer is still told.
    pub fn removal_of(&self, end: &End) -> Option<&Signed> {
        self.bundle
            .removals
            .iter()
            .find(|s| serde_json::from_str::<Removal>(&s.body).is_ok_and(|r| &r.end == end))
    }

    /// What to sign to remove `server_id`, together with the list that leaves it out.
    /// `next` is that list as `signer` will sign it.
    pub fn removal(&self, server_id: &str, next: &str, signer: &str) -> Result<Removal> {
        let member = self
            .member(server_id)
            .context("That computer isn't in the mesh.")?;
        let mut seen: Vec<Id> = self
            .bundle
            .log
            .iter()
            .filter(|s| Some(&s.signer) == member.owner_key.as_ref())
            .map(Signed::id)
            .collect();
        // A computer that leaves signs its own way out.
        if member.owner_key.as_deref() == Some(signer) {
            seen.push(list_id(next, signer));
        }
        Ok(Removal {
            mesh: self.roster().mesh,
            end: member.end,
            seen,
        })
    }

    /// Takes in another computer's copy. Anything not signed by an owner of this mesh is ignored.
    pub fn merge(&mut self, offered: &Bundle) -> Changes {
        let before = self.version();
        let own: Vec<_> = self.bundle.log.iter().map(Step::parse).collect();
        let anchor = own[0].clone();
        let mut known: BTreeSet<Id> = own.iter().map(|s| s.id).collect();
        let mut steps = own;
        for signed in offered.log.iter().rev().take(MAX_LOG) {
            if known.contains(&signed.id()) {
                continue;
            }
            if let Ok(step) = Step::check(signed) {
                if step.roster.mesh == anchor.roster.mesh {
                    known.insert(step.id);
                    steps.push(step);
                }
            }
        }
        steps.sort_by_key(Step::order);
        let mut waiting: Vec<_> = offered
            .removals
            .iter()
            .take(MAX_REMOVALS)
            .filter(|s| !self.bundle.removals.contains(s))
            .filter_map(|s| Some((s, s.removal().ok()?)))
            .filter(|(_, r)| r.mesh == anchor.roster.mesh && !self.is_removed(&r.end))
            .collect();
        let mut removed = vec![];
        // A removal can be signed by a computer only a later list adds, and can change which
        // lists count, so go again until nothing more is accepted.
        loop {
            let kept = replay(&anchor, &steps, &self.removed());
            // Anyone who was ever on the list may remove, even once removed: when two computers
            // remove each other while apart, both are out everywhere, whoever is heard first.
            let signers: BTreeSet<_> = kept
                .iter()
                .flat_map(|s| &s.roster.members)
                .filter_map(|m| m.owner_key.clone())
                .collect();
            let (accepted, rest): (Vec<_>, Vec<_>) = waiting
                .into_iter()
                .partition(|(s, _)| signers.contains(&s.signer));
            waiting = rest;
            for (signed, removal) in accepted {
                if self.bundle.removals.len() < MAX_REMOVALS && !self.is_removed(&removal.end) {
                    self.bundle.removals.push(signed.clone());
                    removed.push(removal.end);
                }
            }
            let settled = replay(&anchor, &steps, &self.removed());
            let same = settled.iter().map(|s| s.id).eq(kept.iter().map(|s| s.id));
            if same && (waiting.is_empty() || !removed_can_grow(&settled, &waiting)) {
                if settled.len() <= MAX_LOG {
                    self.bundle.log = settled.into_iter().map(|s| s.signed).collect();
                }
                break;
            }
        }
        Changes {
            changed: self.version() != before,
            removed,
        }
    }

    /// The link between two computers of this mesh, and whether the hub can stand in for it.
    /// Both sides work it out from the list, so nothing about it is sent or approved again.
    pub fn link(&self, a: &End, b: &End) -> Pair {
        let hub = self.member(&self.roster().hub).map(|m| m.end);
        link(self.roster().mesh, a, b, hub.as_ref())
    }

    pub fn has_backup(&self, a: &End, b: &End) -> bool {
        let hub = self.roster().hub;
        self.member(&hub).is_some() && hub != a.server_id && hub != b.server_id
    }

    /// The two computers link `id` joins, when both are in the mesh now.
    pub fn link_ends(&self, id: &Id) -> Option<(End, End)> {
        let mesh = self.roster().mesh;
        let members = self.members();
        for (i, a) in members.iter().enumerate() {
            for b in &members[i + 1..] {
                if &link(mesh, &a.end, &b.end, None).id == id {
                    return Some((a.end.clone(), b.end.clone()));
                }
            }
        }
        None
    }

    /// The removed computer that link `id` with `me` belonged to, to tell it that it is out.
    pub fn farewell(&self, id: &Id, me: &End) -> Option<End> {
        let mesh = self.roster().mesh;
        self.removed_ends()
            .into_iter()
            .find(|gone| &link(mesh, me, gone, None).id == id)
    }
}

/// No hub: the transport never treats this as an address it may hear from.
const NO_HUB: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 0);

fn link(mesh: Id, a: &End, b: &End, hub: Option<&End>) -> Pair {
    let (first, second) = if fingerprint(a) <= fingerprint(b) {
        (a, b)
    } else {
        (b, a)
    };
    let hub = hub
        .filter(|h| h.server_id != a.server_id && h.server_id != b.server_id)
        .map_or(NO_HUB, |h| h.address);
    Pair {
        id: hash(&[
            LINK_DOMAIN,
            &mesh,
            &fingerprint(first),
            &fingerprint(second),
        ]),
        ends: [first.clone(), second.clone()],
        hub,
    }
}

#[cfg(test)]
mod tests;
