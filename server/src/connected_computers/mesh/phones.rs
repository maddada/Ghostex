//! What this computer knows of the phones that may use all of the user's computers
//! (`ghostex_pair_route::phones`), and of how a phone reaches each one. `phone_rows.rs` follows it
//! here, `phone_page.rs` tells the phone.
//! SEE-ALSO: CDXC:RemotePairing 2026-12-26 DECISION in packages/pair-route/src/phones.rs.
use super::{now_ms, Id, State};
use crate::paths::GxserverPaths;
use ghostex_pair_route::{
    mesh::{Mesh, Signed},
    phones::{self, Card, Host, Hosts, Phones, SignedHost},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// Cards of phones paired with this computer itself. More than anybody has.
const MAX_CARDS: usize = 32;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    /// The mesh the phones and details are about.
    mesh: Option<String>,
    #[serde(default)]
    phones: Phones,
    #[serde(default)]
    hosts: Hosts,
    /// What each phone paired with this computer itself showed, by its device key.
    #[serde(default)]
    cards: BTreeMap<String, Signed>,
    /// Pairings that are over but whose key line needs an administrator to take away, with the
    /// phone's name.
    #[serde(default)]
    lines: BTreeMap<String, String>,
}

pub(super) struct Book {
    path: PathBuf,
    saved: Saved,
    /// Approvals that wait for one click here (Windows keeps the keys behind a prompt).
    pub(super) waiting: BTreeSet<String>,
    /// The file couldn't be written yet.
    unsaved: bool,
}

/// What the check-ins carry of it. Copies from before it skip this part.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Part {
    version: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phones: Option<Phones>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hosts: Option<Hosts>,
}

impl Book {
    pub(super) fn load(paths: &GxserverPaths) -> Self {
        let path = paths.root_dir.join("pairing").join("computer-phones.json");
        let read = std::fs::read(&path).ok();
        let saved = read.map(|bytes| serde_json::from_slice(&bytes));
        if let Some(Err(_)) = &saved {
            // Without it no phone gets in here through the others until they send it again.
            eprintln!("[gxserver] computer-phones.json could not be read; asking your other computers for it");
        }
        Self {
            path,
            saved: saved.and_then(Result::ok).unwrap_or_default(),
            waiting: BTreeSet::new(),
            unsaved: false,
        }
    }

    fn save(&mut self) {
        self.unsaved = !serde_json::to_vec(&self.saved).is_ok_and(|bytes| {
            crate::remote_access::server_links::write_private(&self.path, &bytes);
            std::fs::read(&self.path).is_ok_and(|written| written == bytes)
        });
    }

    pub(super) fn save_again(&mut self) {
        if self.unsaved {
            self.save();
        }
    }

    /// Runs `change` and saves what it did. Returns whether that was anything.
    fn change(&mut self, change: impl FnOnce(&mut Saved)) -> bool {
        let before = serde_json::to_vec(&self.saved).ok();
        change(&mut self.saved);
        let changed = before != serde_json::to_vec(&self.saved).ok();
        if changed {
            self.save();
        }
        changed
    }

    /// Follows who is in `mesh` now. Another mesh starts from nothing.
    pub(super) fn follow(&mut self, mesh: Option<&Mesh>) {
        let Some(mesh) = mesh else { return };
        self.change(|saved| {
            if saved.mesh.as_deref() != Some(mesh.id()) {
                saved.mesh = Some(mesh.id().to_owned());
                saved.phones = Phones::default();
                saved.hosts = Hosts::default();
            }
            saved.phones.merge(&Phones::default(), mesh, now());
            saved.hosts.retain(|id| mesh.member(id).is_some());
        });
    }

    pub(super) fn phones(&self) -> &Phones {
        &self.saved.phones
    }

    pub(super) fn hosts(&self) -> &Hosts {
        &self.saved.hosts
    }

    pub(super) fn cards(&self) -> &BTreeMap<String, Signed> {
        &self.saved.cards
    }

    pub(super) fn lines(&self) -> &BTreeMap<String, String> {
        &self.saved.lines
    }

    pub(super) fn part(&self, mesh: &Mesh, whole: bool) -> Part {
        Part {
            // As for Easy Connect: the others go on telling this computer.
            version: match self.unsaved {
                true => rand::random(),
                false => phones::version(&self.saved.phones, &self.saved.hosts, mesh),
            },
            phones: whole.then(|| self.saved.phones.clone()),
            hosts: whole.then(|| self.saved.hosts.clone()),
        }
    }

    pub(super) fn same(&self, theirs: &Part, mesh: &Mesh) -> bool {
        theirs.version == self.part(mesh, false).version
    }

    pub(super) fn merge(&mut self, phones: &Phones, hosts: &Hosts, mesh: &Mesh) -> bool {
        self.change(|saved| {
            saved.phones.merge(phones, mesh, now());
            saved.hosts.merge(hosts, mesh);
        })
    }

    /// Takes the phone with this device key out for all of them.
    pub(super) fn take_out(&mut self, key: &str) -> bool {
        self.change(|saved| {
            saved.phones.take_out(key, now());
        })
    }

    /// Keeps the card a phone paired with this computer showed: what the owner's app asks about.
    pub(super) fn keep_card(&mut self, card: &Card, signed: Signed) {
        self.change(|saved| {
            let known = saved.cards.get(&card.device_key);
            let newer = known
                .and_then(|known| Card::open(known).ok())
                .is_none_or(|known| known.n < card.n);
            if newer && (known.is_some() || saved.cards.len() < MAX_CARDS) {
                saved.cards.insert(card.device_key.clone(), signed);
            }
        });
    }

    /// Whether the phone made itself a new card since it was let in: the approval is for the old one.
    pub(super) fn has_new_card(&self, key: &str) -> bool {
        let n = |card: Option<&Signed>| card.and_then(|card| Card::open(card).ok()).map(|c| c.n);
        let let_in = n(self.saved.phones.get(key).map(|phone| &phone.card));
        let_in.is_some() && n(self.saved.cards.get(key)) > let_in
    }

    /// Drops the cards of phones that aren't paired with this computer any more.
    pub(super) fn drop_cards(&mut self, paired: &BTreeSet<String>) {
        self.change(|saved| saved.cards.retain(|key, _| paired.contains(key)));
    }

    pub(super) fn line_left(&mut self, id: &str, name: &str) {
        self.change(|saved| {
            saved.lines.insert(id.to_owned(), name.to_owned());
        });
    }

    pub(super) fn line_gone(&mut self, id: &str) {
        self.change(|saved| {
            saved.lines.remove(id);
        });
    }
}

fn now() -> u64 {
    now_ms().unsigned_abs()
}

impl Part {
    /// What it brought, if it was sent whole.
    pub(super) fn whole(&self) -> Option<(&Phones, &Hosts)> {
        self.phones.as_ref().zip(self.hosts.as_ref())
    }
}

impl State {
    /// Runs `change` on what is known of the phones, with the mesh it is about.
    pub(super) fn with_phones<T>(
        &mut self,
        change: impl FnOnce(&mut Book, &Mesh) -> T,
    ) -> Option<T> {
        let mesh = &self.saved.joined.as_ref()?.mesh;
        Some(change(&mut self.phones, mesh))
    }

    /// Signs how phones reach this computer, unless the others know just that already. Returns
    /// whether it is new.
    pub(super) fn sign_host(&mut self, mut host: Host) -> bool {
        let (Some(joined), Some(view)) = (&self.saved.joined, &self.view) else {
            return false;
        };
        let old = self.phones.hosts().get(&view.me);
        host.n = old.as_ref().map_or(0, |old| old.n);
        if old.as_ref() == Some(&host) {
            return false;
        }
        host.n = (host.n + 1).max(now());
        let Ok(signed) = SignedHost::new(&joined.me, &host) else {
            return false;
        };
        let hosts = Hosts::one(view.me.clone(), signed);
        self.phones.merge(&Phones::default(), &hosts, &joined.mesh)
    }
}
