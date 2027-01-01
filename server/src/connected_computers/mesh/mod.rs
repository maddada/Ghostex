//! This computer's copy of the mesh (`ghostex_pair_route::mesh`): who is in, whose agents may
//! work with whom, and the vetoes that follow a removal. It shares the approved pairs' listener.
//!
//! CDXC:RemotePairing 2026-12-22 DECISION:
//! User (Q2200, W769): one Agent access switch per computer, and an existing off switch stays off.
//! Two computers' agents reach each other only while both switches are on; a computer whose switch
//! was never touched keeps the links approved before the mesh. A removed computer stays cut off
//! here on every link until the owner allows it again.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! A computer is known here by its place in the mesh (`MemberId`), not by its server id: another
//! computer of the mesh can claim any server id, but not the certificate behind a place.
mod door;
mod easy;
mod links;
mod manage;
mod phone_lines;
mod phone_page;
mod phone_removal;
mod phone_rows;
mod phones;
mod requests;
mod sync;
#[cfg(test)]
pub(crate) mod tests;

pub(super) use door::{moved_to, ways_to};
pub(crate) use door::{stop_all as stop_door_tunnels, use_helpers};
pub(super) use links::{
    accepts_source, authorizes, checking, is_mesh_link, list, lookup, off, send, shut_out,
    usable_link, CHECKING,
};
pub(crate) use manage::manage;
pub(crate) use phone_page::{phone_page, ENDPOINT as PHONES_ENDPOINT};
pub(crate) use phone_removal::{
    has_others, has_own_login_elsewhere, phone_paired, phone_removed,
    still_open as phones_still_open, wait_for_the_others,
};
pub(crate) use phone_rows::{phones_everywhere, use_phones};
pub(crate) use requests::{
    end_stale as end_stale_requests, requests, ENDPOINT as REQUESTS_ENDPOINT,
};
pub(super) use sync::answer;

use super::pairs;
use crate::paths::GxserverPaths;
use anyhow::{ensure, Context, Result};
use ghostex_pair_route::{
    mesh::{Access, Listed, MemberId, Mesh},
    Identity, Pair, Route,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard,
    },
    time::Instant,
};

pub(crate) const ENDPOINT: &str = "/api/computerMesh";

pub(super) type Id = [u8; 32];

/// Why this computer's agents and another's don't reach each other over the mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Closed {
    NotInMesh,
    /// Nobody turned the switch on for one of the two.
    Unset,
    /// The switch of this computer, or of the other one, is off.
    OffHere,
    OffThere,
    /// Its saved connection was removed on this computer.
    Here,
    /// The saved entry, a server link or a damaged settings file says no on this computer.
    Vetoed,
    /// Two computers in the mesh say they are this one, or there are too many to be the user's.
    Unsure,
    /// Just started or woke up: it asks the others for the newest records first.
    Checking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Block {
    /// It was removed from the mesh: its agents are refused on every link.
    Removed,
    /// Its access, or this computer's, was off when one of the two left the mesh. The off outlives
    /// the switch, on every link.
    Off,
    /// Its saved connection was removed on this computer: the mesh link stays shut here.
    Here,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Blocked {
    name: String,
    why: Block,
    /// Its older approved links still have to be taken away (`pairs::forget_pairs`): when that
    /// removal was, so that an earlier one that ends late doesn't count for it.
    #[serde(default)]
    cutting: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Joined {
    me: Identity,
    mesh: Mesh,
    /// The damaged-settings copy the owner has seen (`pairs::settings_recovery`).
    #[serde(default)]
    settings_recovery: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    joined: Option<Joined>,
    /// The records of each mesh this computer left, by its id. Let in again there by a computer
    /// that is behind, it still knows who was removed and what was off. A damaged copy is refused.
    #[serde(default)]
    left: BTreeMap<String, Mesh>,
    #[serde(default)]
    blocked: BTreeMap<String, Blocked>,
    /// Another computer removed this one, until the owner has seen it.
    #[serde(default)]
    was_removed: bool,
}

/// What the records say about links, worked out once per change.
struct View {
    me: MemberId,
    links: BTreeMap<Id, (MemberId, MemberId)>,
    /// Links to removed computers, only to tell them that they are out.
    farewells: BTreeMap<Id, MemberId>,
}

#[derive(Clone, Copy)]
struct Heard {
    at_ms: i64,
    agreement: Id,
    route: Route,
}

/// This computer's fresh identity while its owner lets it in.
struct Pending {
    me: Identity,
    owner_key: Option<String>,
    nonce: Id,
    until: Instant,
}

struct State {
    path: PathBuf,
    paths: GxserverPaths,
    server_id: String,
    saved: Saved,
    view: Option<View>,
    pending: Option<Pending>,
    /// When the last round of asking every computer ended, on the wall clock, so time asleep
    /// counts.
    checked_ms: Option<i64>,
    /// Counts the times a check stopped counting, so a round under way since before then doesn't
    /// count either.
    unchecked: u64,
    heard: BTreeMap<MemberId, Heard>,
    easy: easy::Easy,
    phones: phones::Book,
}

static MESH: Mutex<Option<State>> = Mutex::new(None);
/// The saved copy can't be read or written, so nothing here knows what it may allow.
static BROKEN: AtomicBool = AtomicBool::new(false);

// Lock order: this one may be held while taking the pairs' or the registry's, never the reverse.
fn mesh() -> MutexGuard<'static, Option<State>> {
    MESH.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the user's computers say of each other, for the checks of an older pair.
pub(super) fn known() -> pairs::Known {
    let guard = mesh();
    let Some(state) = guard.as_ref() else {
        return Default::default();
    };
    let ids = state.mesh().into_iter().flat_map(|mesh| mesh.members());
    ids.map(|m| &m.member.end.server_id)
        .map(|id| (id.clone(), state.peer(id)))
        .collect()
}

fn now_ms() -> i64 {
    crate::security::now_ms() as i64
}

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("pairing").join("computer-mesh.json")
}

impl Saved {
    /// Drops the membership and its key, and keeps what the records said.
    fn leave(&mut self) {
        if let Some(joined) = self.joined.take() {
            let id = joined.mesh.id().to_owned();
            self.left.insert(id, joined.mesh);
        }
    }
}

impl Joined {
    /// This computer in the mesh, while it is in.
    fn listed(&self) -> Option<&Listed> {
        self.mesh
            .members()
            .iter()
            .find(|m| m.member.end == self.me.public)
    }
}

impl View {
    fn new(joined: &Joined) -> Option<Self> {
        let mesh = &joined.mesh;
        let me = joined.listed()?.id.clone();
        let link = |a: &str, b: &str| mesh.link(a, b).map(|(pair, _)| pair.id);
        let members = mesh.members();
        let mut links = BTreeMap::new();
        for (i, a) in members.iter().enumerate() {
            for b in &members[i + 1..] {
                if let Some(id) = link(&a.id, &b.id) {
                    links.insert(id, (a.id.clone(), b.id.clone()));
                }
            }
        }
        Some(Self {
            links,
            farewells: mesh
                .removed()
                .filter_map(|(gone, _)| Some((link(&me, gone)?, gone.to_owned())))
                .collect(),
            me,
        })
    }
}

impl State {
    fn load(paths: &GxserverPaths, server_id: &str) -> Result<Self> {
        let path = file(paths);
        // Reading the mesh checks every record in it again.
        let saved: Saved = match std::fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).context("Could not read the saved computers.")?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(e) => return Err(e).context("Could not read the saved computers."),
        };
        if let Some(joined) = &saved.joined {
            ensure!(
                joined.me.public.server_id == server_id && joined.listed().is_some(),
                "These saved computers belong to a different computer."
            );
        }
        let mut state = Self {
            path,
            paths: paths.clone(),
            server_id: server_id.to_owned(),
            saved,
            view: None,
            pending: None,
            checked_ms: None,
            unchecked: 0,
            heard: BTreeMap::new(),
            easy: easy::Easy::load(paths),
            phones: phones::Book::load(paths),
        };
        if let Some(joined) = &state.saved.joined {
            state.phones.started_in(&joined.mesh);
        }
        state.refresh();
        Ok(state)
    }

    fn refresh(&mut self) {
        self.view = self.saved.joined.as_ref().and_then(View::new);
        if let Some(mesh) = self.mesh().cloned() {
            self.heard.retain(|id, _| mesh.member(id).is_some());
        }
        let mesh = self.saved.joined.as_ref().map(|j| &j.mesh);
        self.easy.follow(mesh);
        self.phones.follow(mesh);
    }

    fn mesh(&self) -> Option<&Mesh> {
        self.saved.joined.as_ref().map(|j| &j.mesh)
    }

    /// Follows `next` and saves it. What it closes is shut at once, saved or not: a change that
    /// can't be saved stops all agent access here until it can be.
    fn commit(&mut self, next: Saved) -> After {
        let (links, off) = (self.open_links(), self.all_off());
        self.saved = next;
        self.refresh();
        self.save();
        let still_open = self.open_links();
        After {
            close: links
                .into_iter()
                .filter(|id| !still_open.contains(id))
                .collect(),
            shut: self.all_off().difference(&off).cloned().collect(),
            ..After::default()
        }
    }

    fn save(&self) {
        let written = serde_json::to_vec(&self.saved).is_ok_and(|bytes| {
            crate::remote_access::server_links::write_private(&self.path, &bytes);
            std::fs::read(&self.path).is_ok_and(|written| written == bytes)
        });
        if BROKEN.swap(!written, Ordering::SeqCst) == written {
            eprintln!(
                "[gxserver] computer-mesh.json {}",
                if written {
                    "was saved again"
                } else {
                    "could not be saved; blocking computer agent access until it is"
                }
            );
        }
    }

    /// The mesh links that may carry something: agents' calls here, others' traffic on the hub.
    fn open_links(&self) -> BTreeSet<Id> {
        let (Some(view), Some(mesh)) = (&self.view, self.mesh()) else {
            return BTreeSet::new();
        };
        view.links
            .iter()
            .filter(|(_, (a, b))| match self.other_end(a, b) {
                Some(other) => mesh.member(other).is_some_and(|m| self.allowed(m).is_ok()),
                None => self.is_hub(),
            })
            .map(|(id, _)| *id)
            .collect()
    }

    fn other_end<'a>(&self, a: &'a str, b: &'a str) -> Option<&'a str> {
        let me = &self.view.as_ref()?.me;
        if a == me {
            Some(b)
        } else {
            (b == me).then_some(a)
        }
    }

    fn is_hub(&self) -> bool {
        self.view
            .as_ref()
            .zip(self.mesh())
            .is_some_and(|(view, mesh)| mesh.hub() == view.me)
    }

    /// This computer's link to `other`, and whether the hub can stand in for it.
    fn pair_with(&self, other: &str) -> Option<(Pair, bool)> {
        self.mesh()?.link(&self.view.as_ref()?.me, other)
    }

    /// The members other than this computer that go by `server_id`: more than one when a computer
    /// claims to be another.
    fn called<'a, 'b>(
        &'a self,
        server_id: &'b str,
    ) -> impl Iterator<Item = &'a Listed> + use<'a, 'b> {
        self.mesh()
            .into_iter()
            .flat_map(|mesh| mesh.members())
            .filter(move |m| {
                m.member.end.server_id == server_id
                    && self.view.as_ref().is_none_or(|v| v.me != m.id)
            })
    }

    /// Whether the mesh lets agents here and on `other` reach each other, leaving out what only
    /// this computer knows (its own settings, how fresh its copy is).
    fn allowed(&self, other: &Listed) -> std::result::Result<(), Closed> {
        let (Some(view), Some(mesh)) = (&self.view, self.mesh()) else {
            return Err(Closed::NotInMesh);
        };
        let mine = mesh.member(&view.me).ok_or(Closed::NotInMesh)?;
        match (mine.access, other.access) {
            (Access::Off, _) => return Err(Closed::OffHere),
            (_, Access::Off) => return Err(Closed::OffThere),
            (Access::On, Access::On) => {}
            _ => return Err(Closed::Unset),
        }
        if mine.doubled || other.doubled || mesh.crowded() {
            return Err(Closed::Unsure);
        }
        match self.saved.blocked.get(&other.member.end.server_id) {
            Some(block) if block.why == Block::Here => Err(Closed::Here),
            Some(_) => Err(Closed::Vetoed),
            None => Ok(()),
        }
    }

    /// Whether agents here and on `server_id` may reach each other over the mesh now.
    fn usable<'a>(&'a self, server_id: &str) -> std::result::Result<&'a Listed, Closed> {
        if BROKEN.load(Ordering::SeqCst) {
            return Err(Closed::Vetoed);
        }
        let mut named = self.called(server_id);
        let member = named.next().ok_or(Closed::NotInMesh)?;
        self.allowed(member)?;
        let joined = self.saved.joined.as_ref().ok_or(Closed::NotInMesh)?;
        let recovery = joined.settings_recovery.as_deref();
        if pairs::saved_access_permits(&self.paths, self.peer(server_id), recovery).is_err() {
            return Err(Closed::Vetoed);
        }
        if !self.checked_lately() {
            return Err(Closed::Checking);
        }
        Ok(member)
    }

    /// What the records and doors say of `server_id`, for Saved computers.
    fn peer(&self, server_id: &str) -> pairs::Peer {
        let mut peer = pairs::Peer::called(server_id);
        for member in self.called(server_id) {
            peer.also(&member.member.end);
            let door = self.easy.doors().get(&member.id);
            if let Some(at) = door.and_then(|door| door.tailscale) {
                peer.also_at(at.ip());
            }
        }
        peer
    }

    /// The entry in Saved computers here that keeps agents off `server_id`, by its name.
    fn blocked_by(&self, server_id: &str) -> Option<String> {
        let recovery = self.saved.joined.as_ref()?.settings_recovery.as_deref();
        pairs::saved_access_permits(&self.paths, self.peer(server_id), recovery).err()?
    }

    /// Whether the mesh forbids agents between here and `server_id` on every link.
    fn is_off(&self, server_id: &str) -> bool {
        if self
            .saved
            .blocked
            .get(server_id)
            .is_some_and(|b| b.why != Block::Here)
        {
            return true;
        }
        // This computer's own switch covers everything its agents reach through a mesh computer.
        let mine_off = self
            .saved
            .joined
            .as_ref()
            .and_then(Joined::listed)
            .is_some_and(|me| me.access == Access::Off);
        self.called(server_id)
            .any(|m| mine_off || m.access == Access::Off)
    }

    /// Whether `server_id` was let in when this computer last looked, and may have been removed
    /// since: until that is checked, its older links stay shut as well.
    fn waits_for_check(&self, server_id: &str) -> bool {
        let me = self.saved.joined.as_ref().and_then(Joined::listed);
        me.is_some_and(|me| me.access == Access::On)
            && !self.checked_lately()
            && self.called(server_id).any(|m| m.access == Access::On)
    }

    fn all_off(&self) -> BTreeSet<String> {
        self.mesh()
            .into_iter()
            .flat_map(|mesh| mesh.members())
            .map(|m| &m.member.end.server_id)
            .chain(self.saved.blocked.keys())
            .filter(|id| self.is_off(id))
            .cloned()
            .collect()
    }

    /// CDXC:RemotePairing 2026-12-22 DECISION:
    /// User (W720, Q2075): after sleep or a restart a computer checks the latest list before it
    /// allows access. Computers that connect directly carry on while the hub is off (Q2199), so
    /// one that can reach nobody else goes by the copy it has once it has asked.
    fn checked_lately(&self) -> bool {
        sync::awake()
            && self
                .checked_ms
                .is_some_and(|at| (0..=sync::STALE_MS).contains(&(now_ms() - at)))
    }

    /// No agent passes until a round that starts from now on has ended.
    fn uncheck(&mut self) {
        self.checked_ms = None;
        self.unchecked += 1;
    }
}

/// What to do once the lock is released: these reach other computers or take other locks.
#[derive(Default)]
#[must_use]
struct After {
    close: Vec<Id>,
    /// Computers the mesh now forbids on older links too: their calls under way end.
    shut: Vec<String>,
    cut_off: Vec<String>,
    /// Said once, right away: to a removed computer that it is out, and to everyone when this
    /// one leaves, since its key is gone afterwards.
    last_words: Vec<sync::LastWords>,
}

impl After {
    fn run(self, paths: &GxserverPaths) {
        for id in &self.close {
            pairs::close_link(id);
        }
        for server in &self.shut {
            pairs::close_links_to(server);
        }
        for server in &self.cut_off {
            super::revoke_grant(server, false, std::time::Duration::from_secs(10));
            super::unregister(server);
        }
        for words in self.last_words {
            let _ = std::thread::Builder::new()
                .name("gx-mesh-last".into())
                .spawn(move || words.say());
        }
        cut_older_links(paths, self.cut_off);
        sync::wake();
        door::wake();
        phone_rows::wake();
    }
}

/// Takes away the older approved links to computers removed from the mesh. Telling the other
/// computers takes a while; one that was under way when gxserver stopped starts over.
fn cut_older_links(paths: &GxserverPaths, servers: Vec<String>) {
    if servers.is_empty() {
        return;
    }
    let paths = paths.clone();
    let _ = std::thread::Builder::new()
        .name("gx-mesh-cut".into())
        .spawn(move || {
            for server in servers {
                let blocked = |state: &State| state.saved.blocked.get(&server)?.cutting;
                let cutting = mesh().as_ref().and_then(blocked);
                // Tried again at the next start when it couldn't be saved.
                if !pairs::forget_pairs(&paths, &server) {
                    continue;
                }
                if let Some(state) = mesh().as_mut() {
                    if let Some(block) = state.saved.blocked.get_mut(&server) {
                        if block.cutting == cutting {
                            block.cutting = None;
                            state.save();
                        }
                    }
                }
            }
        });
}

fn start(paths: &GxserverPaths, server_id: &str) -> Result<()> {
    let mut guard = mesh();
    if let Some(state) = guard.as_ref() {
        ensure!(state.path == file(paths), "Different computer profile.");
        return Ok(());
    }
    let state = State::load(paths, server_id)?;
    let joined = state.saved.joined.is_some();
    let cutting = state
        .saved
        .blocked
        .iter()
        .filter(|(_, block)| block.cutting.is_some())
        .map(|(id, _)| id.clone())
        .collect();
    *guard = Some(state);
    drop(guard);
    BROKEN.store(false, Ordering::SeqCst);
    cut_older_links(paths, cutting);
    if joined {
        // The records still count while Tailscale is down; the listener comes up on its own.
        let _ = pairs::local_node(paths, server_id);
        run(paths);
    }
    Ok(())
}

/// The rounds and the door go on until gxserver ends.
fn run(paths: &GxserverPaths) {
    sync::run();
    door::run(paths);
}

pub(crate) fn restore(paths: &GxserverPaths, server_id: &str) {
    if file(paths).is_file() && start(paths, server_id).is_err() {
        BROKEN.store(true, Ordering::SeqCst);
        eprintln!(
            "[gxserver] computer-mesh.json could not be loaded; blocking computer agent access until it is fixed or removed"
        );
    }
}

/// The owner removed `server_id`'s saved connection on this computer. It stays in the mesh, but
/// agents here and there don't reach each other until the owner allows it again.
pub(super) fn block_here(server_id: &str) {
    let mut guard = mesh();
    let Some(state) = guard.as_mut() else { return };
    let Some(name) = state
        .called(server_id)
        .next()
        .map(|m| m.member.end.name.clone())
    else {
        return;
    };
    if state.saved.blocked.contains_key(server_id) {
        return;
    }
    let mut next = state.saved.clone();
    next.blocked.insert(
        server_id.to_owned(),
        Blocked {
            name,
            why: Block::Here,
            cutting: None,
        },
    );
    let after = state.commit(next);
    let paths = state.paths.clone();
    drop(guard);
    after.run(&paths);
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    *mesh() = None;
    sync::no_beat_for_tests();
    BROKEN.store(false, Ordering::SeqCst);
}
