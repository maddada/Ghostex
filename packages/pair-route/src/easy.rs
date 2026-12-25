//! Easy Connect between the computers of a mesh: where each one's door is, and whether the user
//! wants it at all.
//!
//! CDXC:RemotePairing 2026-12-26 DECISION:
//! User (W928, answer "Yes, with a switch"): "you didn't mention easy pass fallback in case
//! tailscale is off on any machine" and "let people turn it off when connecting (call it fall back
//! to easy pass with i icon explaining what is easy connect)". So when Tailscale is off or missing
//! on one of them, the user's computers reach each other through Easy Connect by themselves, and
//! one switch, on by default, turns that off for all of them. "Easy pass" is Easy Connect.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! None of this is a [`super::mesh::Record`]: a copy from before it refuses a saved file with a
//! kind it doesn't know, and would never agree with the others again. It travels beside the
//! records, in a part of the message those copies skip, and is saved in a file of its own.
//! - A [`Door`] is signed by the key of the computer's own place, so any computer may pass it on
//!   to one that can't reach its owner yet, and none can change it.
//! - A [`Rule`] is signed by an owner's app, like a record. The highest off counts whoever signed
//!   it was ever let in; an on counts only while its signer is in and only above every off, so
//!   an old one that arrives late opens nothing.
use crate::{
    mesh::{can_sign, hash, tailnet, MemberId, Mesh, Signed},
    notes::{Note, Notes, SignedNote},
};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

const RULE_DOMAIN: &str = "ghostex-mesh-easy-connect-v1\n";
const DOOR_DOMAIN: &[u8] = b"GXMESH1-DOOR\0";
const VERSION_DOMAIN: &[u8] = b"GXMESH1-EASY\0";
const MAX_RULE: usize = 512;
const MAX_DOOR: usize = 4 * 1024;
/// How many doors a computer dials at once.
pub const DIAL_KEYS: usize = 8;

/// Whether the computers of `mesh` fall back to Easy Connect, as the app of `by` said it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub mesh: String,
    pub by: MemberId,
    pub n: u64,
    pub on: bool,
}

impl Rule {
    /// The exact text to sign ([`Rule::signing_payload`]) and send.
    pub fn body(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn signing_payload(body: &str) -> Vec<u8> {
        [RULE_DOMAIN.as_bytes(), body.as_bytes()].concat()
    }

    /// What `signed` says, if somebody who was ever let into `mesh` signed it.
    fn open(signed: &Signed, mesh: &Mesh) -> Option<Self> {
        (signed.body.len() <= MAX_RULE && signed.signature.len() <= 128).then_some(())?;
        let rule: Self = serde_json::from_str(&signed.body).ok()?;
        let as_written = rule.body().is_ok_and(|body| body == signed.body);
        (as_written && rule.mesh == mesh.id()).then_some(())?;
        let key = mesh.known(&rule.by)?.owner_key.as_deref();
        let payload = Self::signing_payload(&signed.body);
        signed
            .verify(key.filter(|key| can_sign(key)), &payload)
            .ok()?;
        Some(rule)
    }
}

/// The highest off and the highest on there is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    off: Option<Signed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    on: Option<Signed>,
}

fn number(signed: &Signed) -> Option<(u64, String)> {
    let rule: Rule = serde_json::from_str(&signed.body).ok()?;
    // On a tie every copy keeps the same one.
    Some((rule.n, signed.body.clone()))
}

fn is_in(signed: &Signed, mesh: &Mesh) -> bool {
    serde_json::from_str::<Rule>(&signed.body).is_ok_and(|rule| mesh.member(&rule.by).is_some())
}

impl Rules {
    /// One rule by itself, to hand to [`Self::merge`].
    pub fn one(signed: Signed) -> Self {
        match serde_json::from_str::<Rule>(&signed.body) {
            Ok(rule) if !rule.on => Self {
                off: Some(signed),
                on: None,
            },
            _ => Self {
                off: None,
                on: Some(signed),
            },
        }
    }

    /// Takes in what another computer or the app sent, as far as it counts in `mesh`. Returns
    /// whether anything changed.
    pub fn merge(&mut self, offered: &Self, mesh: &Mesh) -> bool {
        let before = self.clone();
        // Whoever turned it on may be out by now.
        self.on.take_if(|on| !is_in(on, mesh));
        for (offered, on) in [(&offered.off, false), (&offered.on, true)] {
            let slot = if on { &mut self.on } else { &mut self.off };
            let Some(new) = offered else { continue };
            let higher = slot.as_ref().map(number) < Some(number(new));
            if higher
                && (!on || is_in(new, mesh))
                && Rule::open(new, mesh).is_some_and(|rule| rule.on == on)
            {
                *slot = Some(new.clone());
            }
        }
        *self != before
    }

    /// Whether the computers of `mesh` may fall back to Easy Connect.
    pub fn allow(&self, mesh: &Mesh) -> bool {
        let n = |signed: &Signed| number(signed).map(|(n, _)| n);
        let off = self.off.as_ref().and_then(n);
        let on = self.on.as_ref().filter(|on| is_in(on, mesh)).and_then(n);
        off.is_none() || on > off
    }

    /// The number of the last off, which the others confirm.
    pub fn off(&self) -> Option<u64> {
        number(self.off.as_ref()?).map(|(n, _)| n)
    }

    /// Whether every rule in `offered` is one of these.
    pub fn hold(&self, offered: &Self) -> bool {
        (offered.off.is_none() || offered.off == self.off)
            && (offered.on.is_none() || offered.on == self.on)
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The rule for a click on the switch, for the app of `by` to sign.
    pub fn set(&self, mesh: &Mesh, by: &str, on: bool, now_ms: u64) -> Result<Rule> {
        ensure!(
            mesh.member(by).is_some(),
            "This computer isn't connected to the others."
        );
        let both = [&self.off, &self.on];
        let last = both.into_iter().flatten().filter_map(number);
        let last = last.map(|(n, _)| n).max().unwrap_or(0);
        Ok(Rule {
            mesh: mesh.id().to_owned(),
            by: by.to_owned(),
            n: last.saturating_add(1).max(now_ms),
            on,
        })
    }
}

/// How the others reach a computer's own door for its mesh.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Door {
    /// The Easy Connect address, and the port behind it.
    pub address: String,
    pub port: u16,
    /// The keys it dials the others' doors with, one for each it is connected to at a time: two
    /// helpers with one key take the relay from each other. Only such keys get in there.
    pub keys: Vec<String>,
    /// Its Tailscale address now, for one that had none when it was let in ([`no_tailscale`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale: Option<SocketAddr>,
    /// Only grows, so an older one never takes a newer one's place.
    pub n: u64,
}

pub(crate) fn node_key(key: &str) -> bool {
    key.strip_prefix("nodekey:").is_some_and(|rest| {
        rest.len() == 64 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

impl Door {
    /// Both go on a helper's command line.
    fn check(&self) -> Result<()> {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        ensure!(
            self.address.strip_prefix("tc").is_some_and(
                |rest| rest.len() >= 16 && rest.trim_end_matches('=').chars().all(word)
            ) && (1..=DIAL_KEYS).contains(&self.keys.len())
                && self.keys.iter().all(|key| node_key(key))
                && self.port > 1024
                && self.tailscale.is_none_or(|at| tailnet(at.ip())
                    && !no_tailscale(at.ip())
                    && at.port() > 1024),
            "Invalid Easy Connect details."
        );
        Ok(())
    }
}

impl Note for Door {
    const DOMAIN: &'static [u8] = DOOR_DOMAIN;
    const MOST: usize = MAX_DOOR;
    const INVALID: &'static str = "These Easy Connect details aren't from that computer.";

    fn check(&self) -> Result<()> {
        Door::check(self)
    }

    fn n(&self) -> u64 {
        self.n
    }
}

pub type SignedDoor = SignedNote<Door>;
/// The doors of the computers in a mesh.
pub type Doors = Notes<Door>;

/// Two copies with the same one hold the same rules and doors.
pub fn version(rules: &Rules, doors: &Doors, mesh: &Mesh) -> [u8; 32] {
    let body =
        |signed: &Option<Signed>| signed.as_ref().map(|s| s.body.clone()).unwrap_or_default();
    let mut parts = vec![VERSION_DOMAIN.to_vec(), body(&rules.off).into_bytes()];
    parts.push(body(&rules.on).into_bytes());
    doors.mark(mesh, &mut parts);
    let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    hash(&parts)
}

/// The address in the records of a computer without Tailscale: records need one in Tailscale's
/// range, and Tailscale never gives these out (100.115.92.0/23). Nobody answers there.
pub fn stand_in_address() -> Result<SocketAddr> {
    let random: [u8; 4] = ring::rand::generate(&ring::rand::SystemRandom::new())
        .map_err(|_| anyhow::anyhow!("Try again."))?
        .expose();
    let ip = Ipv4Addr::new(100, 115, 92 + (random[0] & 1), 1 + random[1] % 254);
    let port = 20_000 + u16::from_be_bytes([random[2], random[3]]) % 40_000;
    Ok(SocketAddr::new(IpAddr::V4(ip), port))
}

pub fn no_tailscale(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(ip) if matches!(ip.octets(), [100, 115, 92 | 93, _]))
}

#[cfg(test)]
mod tests;
