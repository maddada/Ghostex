//! This computer's copy of the mesh (`ghostex_pair_route::mesh`): who is in, whose agents may
//! work with whom, and the vetoes that follow a removal. It shares the approved pairs' listener.
//!
//! CDXC:RemotePairing 2026-12-22 DECISION:
//! User (Q2200, W769): one Agent access switch per computer, and an existing off switch stays off.
//! Two computers' agents reach each other only while both switches are on; a computer whose switch
//! was never touched keeps the links approved before the mesh. A removed computer stays cut off
//! here on every link until the owner allows it again.
mod links;
mod manage;
mod sync;
#[cfg(test)]
mod tests;

pub(super) use links::{
    accepts_source, authorizes, is_mesh_link, list, lookup, off, send, usable_link,
};
pub(crate) use manage::manage;
pub(super) use sync::answer;

use super::pairs;
use crate::paths::GxserverPaths;
use anyhow::{ensure, Context, Result};
use ghostex_pair_route::{
    mesh::{Access, Member, Mesh},
    End, Identity, Pair,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard,
    },
    time::Instant,
};

pub(crate) const ENDPOINT: &str = "/api/computerMesh";

/// CDXC:RemotePairing 2026-12-22 DECISION:
/// W731's brief asks for Agent access off by default; the user's earlier answer (Q2200, 21 Dec)
/// was on. Off until the user settles it on the W731 page; this is the one place to change.
pub(super) const NEW_MEMBER_ACCESS_ON: bool = false;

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
    /// Saved computers, a server link or a damaged settings file says no on this computer.
    Vetoed,
    /// Just started or woke up: it asks the others for the newest list first.
    Checking,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Block {
    /// It was removed from the mesh: its agents are refused on every link.
    Removed,
    /// Its saved connection was removed on this computer: the mesh link stays shut here.
    Here,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Blocked {
    name: String,
    why: Block,
}

#[derive(Clone, Serialize, Deserialize)]
struct Joined {
    me: Identity,
    mesh: Mesh,
    /// The damaged-settings copy the owner has seen (`pairs::settings_recovery`).
    #[serde(default)]
    settings_recovery: Option<String>,
}

/// A computer the owner chose while it was away. Their app adds it when it connects.
#[derive(Clone, Serialize, Deserialize)]
struct Wanted {
    name: String,
    on: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    joined: Option<Joined>,
    #[serde(default)]
    blocked: BTreeMap<String, Blocked>,
    #[serde(default)]
    wanted: BTreeMap<String, Wanted>,
    /// Another computer removed this one, until the owner has seen it.
    #[serde(default)]
    was_removed: bool,
}

/// What the list says, worked out once per change.
struct View {
    members: Vec<Member>,
    links: BTreeMap<Id, (End, End)>,
    farewells: BTreeMap<Id, End>,
    agreement: Id,
    version: Id,
}

#[derive(Clone, Copy)]
struct Heard {
    at_ms: i64,
    agreement: Id,
    direct: bool,
}

struct State {
    path: PathBuf,
    paths: GxserverPaths,
    server_id: String,
    saved: Saved,
    view: Option<View>,
    pending: Option<(Identity, Id, Instant)>,
    /// When the last round of asking every computer ended, on the wall clock, so time asleep
    /// counts.
    checked_ms: Option<i64>,
    heard: BTreeMap<String, Heard>,
}

static MESH: Mutex<Option<State>> = Mutex::new(None);
static BROKEN: AtomicBool = AtomicBool::new(false);

// Lock order: this one may be held while taking the pairs' or the registry's, never the reverse.
fn mesh() -> MutexGuard<'static, Option<State>> {
    MESH.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    crate::security::now_ms() as i64
}

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("pairing").join("computer-mesh.json")
}

impl View {
    fn new(joined: &Joined) -> Self {
        let mesh = &joined.mesh;
        let members = mesh.members();
        let mut links = BTreeMap::new();
        for (i, a) in members.iter().enumerate() {
            for b in &members[i + 1..] {
                links.insert(mesh.link(&a.end, &b.end).id, (a.end.clone(), b.end.clone()));
            }
        }
        Self {
            farewells: mesh
                .removed_ends()
                .into_iter()
                .map(|gone| (mesh.link(&joined.me.public, &gone).id, gone))
                .collect(),
            agreement: mesh.agreement(),
            version: mesh.version(),
            members,
            links,
        }
    }

    fn member(&self, server_id: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.end.server_id == server_id)
    }
}

impl State {
    fn load(paths: &GxserverPaths, server_id: &str) -> Result<Self> {
        let path = file(paths);
        let saved: Saved = match std::fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).context("Could not read the saved mesh.")?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(e) => return Err(e).context("Could not read the saved mesh."),
        };
        if let Some(joined) = &saved.joined {
            joined.mesh.verify()?;
            ensure!(
                joined.me.public.server_id == server_id,
                "This mesh membership belongs to a different computer."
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
            heard: BTreeMap::new(),
        };
        state.refresh();
        Ok(state)
    }

    fn refresh(&mut self) {
        self.view = self.saved.joined.as_ref().map(View::new);
    }

    /// Saves `next` before anything uses it, then follows it: what it closes is shut at once.
    fn commit(&mut self, next: Saved) -> Result<After> {
        let bytes = serde_json::to_vec(&next).context("Couldn't save the mesh.")?;
        crate::remote_access::server_links::write_private(&self.path, &bytes);
        ensure!(
            std::fs::read(&self.path).is_ok_and(|written| written == bytes),
            "Couldn't save the mesh."
        );
        let before: Vec<_> = self.open_links();
        self.saved = next;
        self.refresh();
        let after = self.open_links();
        Ok(After {
            close: before
                .into_iter()
                .filter(|id| !after.contains(id))
                .collect(),
            ..After::default()
        })
    }

    /// The mesh links that may carry something: agents' calls here, others' traffic on the hub.
    fn open_links(&self) -> Vec<Id> {
        let Some(view) = &self.view else {
            return vec![];
        };
        view.links
            .iter()
            .filter(|(_, (a, b))| {
                let on = |end: &End| {
                    view.member(&end.server_id)
                        .is_some_and(|m| Access::from(m.access) == Access::On)
                };
                match self.other_end(a, b) {
                    Some(_) => on(a) && on(b),
                    None => self.is_hub(),
                }
            })
            .map(|(id, _)| *id)
            .collect()
    }

    fn me(&self) -> Option<&End> {
        self.saved.joined.as_ref().map(|j| &j.me.public)
    }

    fn other_end<'a>(&self, a: &'a End, b: &'a End) -> Option<&'a End> {
        let me = self.me()?;
        if a == me {
            Some(b)
        } else {
            (b == me).then_some(a)
        }
    }

    fn is_hub(&self) -> bool {
        self.saved
            .joined
            .as_ref()
            .is_some_and(|j| j.mesh.roster().hub == self.server_id)
    }

    fn pair_with(&self, end: &End) -> Option<(Pair, bool)> {
        let joined = self.saved.joined.as_ref()?;
        Some((
            joined.mesh.link(&joined.me.public, end),
            joined.mesh.has_backup(&joined.me.public, end),
        ))
    }

    /// Whether agents here and on `server_id` may reach each other over the mesh now.
    fn usable(&self, server_id: &str) -> std::result::Result<&Member, Closed> {
        let view = self.view.as_ref().ok_or(Closed::NotInMesh)?;
        let member = view
            .member(server_id)
            .filter(|_| server_id != self.server_id)
            .ok_or(Closed::NotInMesh)?;
        let mine = view.member(&self.server_id).ok_or(Closed::NotInMesh)?;
        match (Access::from(mine.access), Access::from(member.access)) {
            (Access::Off, _) => return Err(Closed::OffHere),
            (_, Access::Off) => return Err(Closed::OffThere),
            (Access::On, Access::On) => {}
            _ => return Err(Closed::Unset),
        }
        let joined = self.saved.joined.as_ref().ok_or(Closed::NotInMesh)?;
        if self.saved.blocked.contains_key(server_id)
            || !pairs::saved_access_permits(
                &self.paths,
                server_id,
                joined.settings_recovery.as_deref(),
            )
        {
            return Err(Closed::Vetoed);
        }
        if !self.checked_lately() {
            return Err(Closed::Checking);
        }
        Ok(member)
    }

    /// CDXC:RemotePairing 2026-12-22 DECISION:
    /// User (W720, Q2075): after sleep or a restart a computer checks the latest list before it
    /// allows access. Computers that connect directly carry on while the hub is off (Q2199), so
    /// one that can reach nobody else goes by the list it has once it has asked.
    fn checked_lately(&self) -> bool {
        self.checked_ms
            .is_some_and(|at| (0..=sync::STALE_MS).contains(&(now_ms() - at)))
    }
}

/// What to do once the lock is released: these reach other computers or take other locks.
#[derive(Default)]
#[must_use]
struct After {
    close: Vec<Id>,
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
        for server in &self.cut_off {
            super::revoke_grant(server, false, std::time::Duration::from_secs(10));
            super::unregister(server);
        }
        for words in self.last_words {
            let _ = std::thread::Builder::new()
                .name("gx-mesh-last".into())
                .spawn(move || words.say());
        }
        if !self.cut_off.is_empty() {
            // The other computers may be away, and telling them takes a while.
            let paths = paths.clone();
            let _ = std::thread::Builder::new()
                .name("gx-mesh-cut".into())
                .spawn(move || {
                    for server in self.cut_off {
                        pairs::forget_pairs(&paths, &server);
                    }
                });
        }
        sync::wake();
    }
}

fn start(paths: &GxserverPaths, server_id: &str) -> Result<()> {
    let mut guard = mesh();
    if let Some(state) = guard.as_ref() {
        ensure!(state.path == file(paths), "Different computer profile.");
        return Ok(());
    }
    let state = State::load(paths, server_id)?;
    let joined = state.saved.joined.is_some();
    *guard = Some(state);
    drop(guard);
    BROKEN.store(false, Ordering::SeqCst);
    if joined {
        // The list still counts while Tailscale is down; the listener comes up on its own.
        let _ = pairs::local_node(paths, server_id);
        sync::run();
    }
    Ok(())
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
    let Some(member) = state.view.as_ref().and_then(|v| v.member(server_id)) else {
        return;
    };
    if server_id == state.server_id || state.saved.blocked.contains_key(server_id) {
        return;
    }
    let (pair_id, name) = (
        state.pair_with(&member.end).map(|(pair, _)| pair.id),
        member.end.name.clone(),
    );
    let mut next = state.saved.clone();
    next.blocked.insert(
        server_id.to_owned(),
        Blocked {
            name,
            why: Block::Here,
        },
    );
    if state.commit(next).is_err() {
        // Nothing was saved, so hold it for as long as this gxserver runs.
        BROKEN.store(true, Ordering::SeqCst);
        eprintln!("[gxserver] could not save the removed computer; blocking computer agent access");
    }
    drop(guard);
    if let Some(id) = pair_id {
        pairs::close_link(&id);
    }
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    *mesh() = None;
    BROKEN.store(false, Ordering::SeqCst);
}
