//! What this computer knows of Easy Connect between the user's computers: whether they want it, and
//! where each one's door is (`ghostex_pair_route::easy`). `door.rs` runs the door and dials.
//! SEE-ALSO: CDXC:RemotePairing 2026-12-26 DECISION in packages/pair-route/src/easy.rs.
use super::{now_ms, sync::LastWords, Id, State};
use crate::paths::GxserverPaths;
use ghostex_pair_route::{
    easy::{self, Door, Doors, Rules, SignedDoor},
    mesh::{Bundle, MemberId, Mesh},
    Pair,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, time::Instant};

/// How long a removed computer that can only be reached through its door is still told that it is
/// out.
const OWED_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// How long the door still takes the others' check-ins once it is off: the one that says so needs
/// its answer.
const LAST_ANSWERS: std::time::Duration = std::time::Duration::from_secs(3);

/// A removal that computer hasn't heard of, and the way there.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Owed {
    pub(super) door: Door,
    pub(super) pair: Pair,
    pub(super) words: Bundle,
    until: i64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    /// The mesh all of this is about.
    mesh: Option<String>,
    #[serde(default)]
    rules: Rules,
    #[serde(default)]
    doors: Doors,
    #[serde(default)]
    owed: BTreeMap<MemberId, Owed>,
    /// Which offs each computer confirmed ([`Rules::offs`]). Until then it may still have its
    /// door open.
    #[serde(default)]
    told: BTreeMap<MemberId, Id>,
    /// It is off in this mesh. Once this computer is in none, that is how the next one starts.
    #[serde(default)]
    off: bool,
    /// When the user turned it off in the app here, while no group knows it. Whoever brings this
    /// computer in reads it and asks first.
    #[serde(default)]
    said: Option<u64>,
    /// The last of those the user saw on another computer, and chose there.
    #[serde(default)]
    answered: Option<u64>,
    /// The file couldn't be read. Nobody knows whether it was off, so it is until an owner's app
    /// turns it on.
    #[serde(default)]
    damaged: bool,
}

pub(super) struct Easy {
    path: PathBuf,
    saved: Saved,
    /// It couldn't be written yet, so the others aren't told that this computer knows.
    unsaved: bool,
    shut: Option<Instant>,
}

/// What the check-ins carry of it. Copies from before it skip this part.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Part {
    version: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rules: Option<Rules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    doors: Option<Doors>,
}

/// Something wrong in here must not stop the records beside it.
pub(super) fn lenient<'de, T, D>(from: D) -> Result<Option<T>, D::Error>
where
    T: serde::de::DeserializeOwned,
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(from)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

impl Easy {
    pub(super) fn load(paths: &GxserverPaths) -> Self {
        let path = paths.root_dir.join("pairing").join("computer-doors.json");
        let saved = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Saved::default()),
            Err(_) => None,
        };
        let saved = saved.unwrap_or_else(|| {
            eprintln!("[gxserver] computer-doors.json could not be read; Easy Connect between your computers stays off until you turn it on again");
            Saved {
                damaged: true,
                ..Saved::default()
            }
        });
        Self {
            path,
            saved,
            unsaved: false,
            shut: None,
        }
    }

    fn save(&mut self) {
        self.unsaved = !serde_json::to_vec(&self.saved).is_ok_and(|bytes| {
            crate::remote_access::server_links::write_private(&self.path, &bytes);
            std::fs::read(&self.path).is_ok_and(|written| written == bytes)
        });
    }

    pub(super) fn unsaved(&self) -> bool {
        self.unsaved
    }

    pub(super) fn save_again(&mut self) {
        if self.unsaved {
            self.save();
        }
    }

    /// Follows who is in `mesh` now. Another mesh starts from nothing.
    pub(super) fn follow(&mut self, mesh: Option<&Mesh>) {
        let Some(mesh) = mesh else { return };
        if self.saved.mesh.as_deref() != Some(mesh.id()) {
            // What can't be read was about the mesh this computer is in, or was.
            let damaged = self.saved.damaged && self.saved.mesh.is_none();
            self.saved = Saved {
                mesh: Some(mesh.id().to_owned()),
                damaged,
                said: self.saved.said,
                answered: self.saved.answered,
                ..Saved::default()
            };
            return self.save();
        }
        let before = (self.saved.doors.clone(), self.saved.rules.clone());
        self.saved.doors.retain(|id| mesh.member(id).is_some());
        self.saved.rules.merge(&Rules::default(), mesh);
        self.saved.off = !self.on(mesh);
        let (owed, told) = (self.saved.owed.len(), self.saved.told.len());
        let now = now_ms();
        // One that was let in again isn't told that it is out.
        self.saved
            .owed
            .retain(|id, owed| mesh.member(id).is_none() && owed.until > now);
        self.saved.told.retain(|id, _| mesh.member(id).is_some());
        if before != (self.saved.doors.clone(), self.saved.rules.clone())
            || (owed, told) != (self.saved.owed.len(), self.saved.told.len())
        {
            self.save();
        }
    }

    /// Whether the computers of `mesh` fall back to Easy Connect.
    pub(super) fn on(&self, mesh: &Mesh) -> bool {
        !self.saved.damaged && self.saved.rules.allow(mesh)
    }

    /// Whether it was off in the mesh this computer was in last.
    pub(super) fn was_off(&self) -> bool {
        self.saved.damaged || self.saved.off
    }

    /// The app here has an off that waits for a group, or none any more.
    pub(super) fn say_off(&mut self, said: Option<u64>) {
        self.saved.said = said;
        self.save();
    }

    /// The user saw the off `said` on the computer that brought this one in, and chose there.
    pub(super) fn answer(&mut self, said: u64) {
        if self.saved.said == Some(said) {
            (self.saved.said, self.saved.answered) = (None, Some(said));
            self.save();
        }
    }

    pub(super) fn said(&self) -> (Option<u64>, Option<u64>) {
        (self.saved.said, self.saved.answered)
    }

    /// Whether they would in `mesh` once the owner's app here also said `rules`.
    pub(super) fn would_be_on(&self, rules: &Rules, mesh: &Mesh) -> bool {
        let mut after = self.saved.rules.clone();
        after.merge(rules, mesh);
        let trusted = !self.saved.damaged || !rules.is_empty() && after.hold(rules);
        trusted && after.allow(mesh)
    }

    /// Whether this computer's door takes a check-in now, though no call.
    pub(super) fn just_shut(&self) -> bool {
        self.shut.is_some_and(|at| at.elapsed() < LAST_ANSWERS)
    }

    pub(super) fn rules(&self) -> &Rules {
        &self.saved.rules
    }

    pub(super) fn doors(&self) -> &Doors {
        &self.saved.doors
    }

    /// Whether `id` may still have its door open, because it hasn't confirmed that all are off.
    pub(super) fn has_to_hear(&self, id: &str) -> bool {
        let offs = self.saved.rules.offs();
        offs.is_some() && self.saved.told.get(id) != offs.as_ref()
    }

    pub(super) fn owed(&self) -> Vec<(MemberId, Owed)> {
        let owed = self.saved.owed.iter();
        owed.map(|(id, owed)| (id.clone(), owed.clone())).collect()
    }

    pub(super) fn owe(&mut self, id: &str, door: Door, pair: Pair, words: Bundle) {
        let until = now_ms() + OWED_MS;
        let owed = Owed {
            door,
            pair,
            words,
            until,
        };
        self.saved.owed.insert(id.to_owned(), owed);
        self.save();
    }

    pub(super) fn paid(&mut self, id: &str) {
        if self.saved.owed.remove(id).is_some() {
            self.save();
        }
    }

    pub(super) fn part(&self, mesh: &Mesh, whole: bool) -> Part {
        Part {
            // One that isn't saved is like no other copy, so nobody takes it as confirmed.
            version: match self.unsaved {
                true => rand::random(),
                false => easy::version(&self.saved.rules, &self.saved.doors, mesh),
            },
            rules: whole.then(|| self.saved.rules.clone()),
            doors: whole.then(|| self.saved.doors.clone()),
        }
    }

    /// Whether `id`, which sent `theirs`, holds the same as this computer. That also confirms an
    /// offs.
    pub(super) fn same(&mut self, id: &str, theirs: &Part, mesh: &Mesh) -> bool {
        let same = theirs.version == self.part(mesh, false).version;
        if let (true, Some(offs)) = (same, self.saved.rules.offs()) {
            if self.saved.told.insert(id.to_owned(), offs) != Some(offs) {
                self.save();
            }
        }
        same
    }

    /// Takes in rules and doors, as far as they are signed by who may say so. Returns whether
    /// anything changed. Only `app`, the owner's own, turns it on again after damage.
    pub(super) fn merge(&mut self, rules: &Rules, doors: &Doors, mesh: &Mesh, app: bool) -> bool {
        let was_on = self.on(mesh);
        let mut changed = self.saved.rules.merge(rules, mesh);
        changed |= self.saved.doors.merge(doors, mesh);
        if app && self.saved.damaged && !rules.is_empty() && self.saved.rules.hold(rules) {
            self.saved.damaged = !self.saved.rules.allow(mesh);
            changed = true;
        }
        if was_on && !self.on(mesh) {
            self.shut = Some(Instant::now());
        }
        self.saved.off = !self.on(mesh);
        if changed {
            self.save();
        }
        changed
    }
}

impl Part {
    /// What it brought, if it was sent whole.
    pub(super) fn whole(&self) -> Option<(&Rules, &Doors)> {
        self.rules.as_ref().zip(self.doors.as_ref())
    }
}

impl State {
    pub(super) fn easy_on(&self) -> bool {
        self.mesh().is_some_and(|mesh| self.easy.on(mesh))
    }

    /// Runs `change` on what is known of Easy Connect, with the mesh it is about.
    pub(super) fn with_easy<T>(&mut self, change: impl FnOnce(&mut Easy, &Mesh) -> T) -> Option<T> {
        let mesh = &self.saved.joined.as_ref()?.mesh;
        Some(change(&mut self.easy, mesh))
    }

    /// This computer's own door as the others know it.
    pub(super) fn own_door(&self) -> Option<Door> {
        self.easy.doors().get(&self.view.as_ref()?.me)
    }

    /// Signs `door` for this computer's place, unless the others know just that already. Returns
    /// whether it is new.
    pub(super) fn sign_door(&mut self, mut door: Door) -> bool {
        let old = self.own_door();
        door.n = old.as_ref().map_or(0, |old| old.n);
        if old.as_ref() == Some(&door) {
            return false;
        }
        door.n = (door.n + 1).max(now_ms().unsigned_abs());
        let (Some(joined), Some(view)) = (&self.saved.joined, &self.view) else {
            return false;
        };
        let Ok(signed) = SignedDoor::new(&joined.me, &door) else {
            return false;
        };
        let doors = Doors::one(view.me.clone(), signed);
        self.easy
            .merge(&Rules::default(), &doors, &joined.mesh, false)
    }
}

impl LastWords {
    /// Kept until that computer heard them, when its door is the only way there.
    pub(super) fn remember(self) {
        let Some((id, door)) = self.door else { return };
        let Some(words) = self.message.bundle else {
            return;
        };
        if let Some(state) = super::mesh().as_mut() {
            let mesh = state.mesh();
            let me = state.saved.joined.as_ref().map(|j| &j.me.public);
            // Without this computer's old key there is no saying it later.
            if me == Some(&self.me.public) && mesh.is_some_and(|mesh| mesh.member(&id).is_none()) {
                state.easy.owe(&id, door, self.pair, words);
            }
        }
    }
}
