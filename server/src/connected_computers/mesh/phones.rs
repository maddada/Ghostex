//! What this computer knows of the phones that may use all of the user's computers
//! (`ghostex_pair_route::phones`), and of how a phone reaches each one. `phone_rows.rs` follows it
//! here, `phone_page.rs` tells the phone.
//! SEE-ALSO: CDXC:RemotePairing 2026-12-26 DECISION in packages/pair-route/src/phones.rs.
use super::{now_ms, Id, State};
use crate::paths::GxserverPaths;
use ghostex_pair_route::{
    mesh::{Mesh, Signed},
    phones::{
        self, AllFollowed, Card, Followed, Host, Hosts, Outs, Phones, SignedFollowed, SignedHost,
    },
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
    /// The mesh the phones and details are about, or the last one. The marks of the phones that
    /// were taken out outlive it.
    mesh: Option<String>,
    #[serde(default)]
    phones: Phones,
    #[serde(default)]
    hosts: Hosts,
    /// What each computer said about the phones that were taken out.
    #[serde(default)]
    notes: AllFollowed,
    /// The marks this computer has followed. A pairing made here since then stays.
    #[serde(default)]
    followed: Outs,
    /// Marks from here that no other computer has heard of, because this one was in no mesh.
    #[serde(default)]
    alone: Outs,
    /// The phones taken out on this computer, until all of the others have followed.
    #[serde(default)]
    pub(super) removed: BTreeMap<String, Removed>,
    /// What each phone paired with this computer itself showed, by its device key.
    #[serde(default)]
    cards: BTreeMap<String, Signed>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Removed {
    pub(super) name: String,
    pub(super) at_ms: u64,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notes: Option<AllFollowed>,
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

    /// Follows who is in `mesh` now. Another mesh starts from nothing but the marks.
    pub(super) fn follow(&mut self, mesh: Option<&Mesh>) {
        let Some(mesh) = mesh else { return };
        self.change(|saved| {
            if saved.mesh.as_deref() != Some(mesh.id()) {
                saved.mesh = Some(mesh.id().to_owned());
                saved.phones.forget_approvals();
                saved.hosts = Hosts::default();
                saved.notes = AllFollowed::default();
            }
            saved.alone.clear();
            saved.phones.merge(&Phones::default(), mesh);
            saved.hosts.retain(|id| mesh.member(id).is_some());
            saved.notes.retain(|id| mesh.member(id).is_some());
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

    pub(super) fn notes(&self) -> &AllFollowed {
        &self.saved.notes
    }

    pub(super) fn removed(&self) -> &BTreeMap<String, Removed> {
        &self.saved.removed
    }

    pub(super) fn was_in_a_mesh(&self) -> bool {
        self.saved.mesh.is_some()
    }

    pub(super) fn part(&self, mesh: &Mesh, whole: bool) -> Part {
        Part {
            // As for Easy Connect: the others go on telling this computer.
            version: match self.unsaved {
                true => rand::random(),
                false => {
                    let saved = &self.saved;
                    phones::version(&saved.phones, &saved.hosts, &saved.notes, mesh)
                }
            },
            phones: whole.then(|| self.saved.phones.clone()),
            hosts: whole.then(|| self.saved.hosts.clone()),
            notes: whole.then(|| self.saved.notes.clone()),
        }
    }

    /// The last words for a computer that is out: which phones are out, too.
    pub(super) fn last_part(&self) -> Part {
        let mut phones = self.saved.phones.clone();
        phones.forget_approvals();
        Part {
            version: rand::random(),
            phones: Some(phones),
            ..Part::default()
        }
    }

    pub(super) fn same(&self, theirs: &Part, mesh: &Mesh) -> bool {
        theirs.version == self.part(mesh, false).version
    }

    pub(super) fn merge(&mut self, phones: &Phones, hosts: &Hosts, mesh: &Mesh) -> bool {
        self.change(|saved| {
            saved.phones.merge(phones, mesh);
            saved.hosts.merge(hosts, mesh);
        })
    }

    pub(super) fn take_in_notes(&mut self, notes: &AllFollowed, mesh: &Mesh) -> bool {
        self.change(|saved| {
            saved.notes.merge(notes, mesh);
        })
    }

    /// Takes in which phones were taken out elsewhere.
    pub(super) fn hear(&mut self, outs: &Outs) -> bool {
        self.change(|saved| {
            saved.phones.hear(outs);
        })
    }

    /// Takes the phone with this device key out for all of them. Its pairing here is gone by now.
    /// `alone`: this computer is in no mesh. Returns whether that is saved.
    pub(super) fn take_out(&mut self, key: &str, name: &str, alone: bool) -> bool {
        self.change(|saved| {
            let mark = saved.phones.take_out(key);
            let marks = saved.phones.outs(key).cloned().unwrap_or_default();
            if alone {
                saved.alone.entry(key.to_owned()).or_default().insert(mark);
            } else {
                let removed = Removed {
                    name: name.to_owned(),
                    at_ms: now(),
                };
                saved.removed.insert(key.to_owned(), removed);
            }
            saved.followed.insert(key.to_owned(), marks);
        });
        !self.unsaved
    }

    /// The phone with this device key was paired with this computer by hand. While it was in no
    /// mesh, that is all there is to say about a Remove here.
    pub(super) fn paired_again(&mut self, key: &str) {
        self.change(|saved| {
            saved.removed.remove(key);
            if let Some(marks) = saved.alone.remove(key) {
                saved.phones.unmark(key, &marks);
            }
        });
    }

    /// The marks this computer hasn't followed yet.
    pub(super) fn unfollowed(&self) -> Outs {
        let all = self.saved.phones.all_outs().iter();
        all.filter(|(key, marks)| {
            let followed = self.saved.followed.get(*key);
            followed.is_none_or(|followed| !marks.is_subset(followed))
        })
        .map(|(key, marks)| (key.clone(), marks.clone()))
        .collect()
    }

    pub(super) fn followed(&mut self, outs: Outs) {
        self.change(|saved| {
            for (key, marks) in outs {
                saved.followed.entry(key).or_default().extend(marks);
            }
        });
    }

    /// Keeps only the removed phones that `keep` says are still somewhere.
    pub(super) fn keep_removed(&mut self, keep: impl Fn(&str) -> bool) {
        self.change(|saved| saved.removed.retain(|key, _| keep(key)));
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
}

pub(super) fn now() -> u64 {
    now_ms().unsigned_abs()
}

impl Part {
    /// What it brought, if it was sent whole.
    pub(super) fn whole(&self) -> Option<(&Phones, &Hosts)> {
        self.phones.as_ref().zip(self.hosts.as_ref())
    }

    /// The phones it says were taken out.
    pub(super) fn outs(&self) -> Option<&Outs> {
        let outs = self.phones.as_ref()?.all_outs();
        (!outs.is_empty()).then_some(outs)
    }

    pub(super) fn notes(&self) -> Option<&AllFollowed> {
        self.notes.as_ref()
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

    /// Signs what this computer did about the phones that were taken out, as [`Self::sign_host`].
    pub(super) fn sign_followed(&mut self, mut note: Followed) -> bool {
        let (Some(joined), Some(view)) = (&self.saved.joined, &self.view) else {
            return false;
        };
        let old = self.phones.notes().get(&view.me);
        note.n = old.as_ref().map_or(0, |old| old.n);
        if old.as_ref() == Some(&note) {
            return false;
        }
        note.n = (note.n + 1).max(now());
        let Ok(signed) = SignedFollowed::new(&joined.me, &note) else {
            return false;
        };
        let notes = AllFollowed::one(view.me.clone(), signed);
        self.phones.take_in_notes(&notes, &joined.mesh)
    }
}
