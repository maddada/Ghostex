//! Keeping the copies alike: every computer asks every other one each minute, and at once after a
//! change. This is the only thing a mesh link carries while Agent access is off.
use super::{mesh, now_ms, After, Block, Blocked, Closed, Heard, Id, Joined, Saved, State};
use anyhow::{Context, Result};
use ghostex_pair_route::{
    mesh::{Bundle, Signed},
    End, Identity, Pair, Route,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Condvar, Mutex,
    },
    time::Duration,
};

const EVERY: Duration = Duration::from_secs(60);
/// A round older than this means the computer slept, or its clock moved.
pub(super) const STALE_MS: i64 = 4 * 60 * 1000;

#[derive(Serialize, Deserialize)]
struct Message {
    version: Id,
    agreement: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bundle: Option<Bundle>,
    /// Sent to a computer that is out, instead of the list: the signed removal, nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removed: Option<Signed>,
}

static DUE: Mutex<bool> = Mutex::new(false);
static RING: Condvar = Condvar::new();

/// Asks for a round now.
pub(super) fn wake() {
    *DUE.lock().unwrap_or_else(|e| e.into_inner()) = true;
    RING.notify_all();
}

/// Starts the rounds, once per gxserver.
pub(super) fn run() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return wake();
    }
    let spawned = std::thread::Builder::new()
        .name("gx-mesh".into())
        .spawn(|| loop {
            *DUE.lock().unwrap_or_else(|e| e.into_inner()) = false;
            round();
            let due = DUE.lock().unwrap_or_else(|e| e.into_inner());
            // Short waits, so a computer that slept through one checks soon after it wakes.
            let mut due = due;
            let mut waited = Duration::ZERO;
            while !*due && waited < EVERY && !overslept() {
                let step = Duration::from_secs(5);
                due = RING
                    .wait_timeout(due, step)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
                waited += step;
            }
        });
    if spawned.is_err() {
        STARTED.store(false, Ordering::SeqCst);
    }
}

fn overslept() -> bool {
    mesh()
        .as_ref()
        .is_some_and(|s| s.saved.joined.is_some() && !s.checked_lately())
}

/// Asks every other computer once, all at the same time.
pub(super) fn round() {
    let servers: Vec<String> = {
        let guard = mesh();
        let Some(state) = guard.as_ref() else { return };
        let Some(view) = &state.view else { return };
        view.members
            .iter()
            .map(|m| m.end.server_id.clone())
            .filter(|id| id != &state.server_id)
            .collect()
    };
    std::thread::scope(|scope| {
        for server in &servers {
            let _ = std::thread::Builder::new()
                .name("gx-mesh-sync".into())
                .spawn_scoped(scope, move || {
                    let _ = sync_with(server);
                });
        }
    });
    if let Some(state) = mesh().as_mut() {
        state.checked_ms = Some(now_ms());
    }
}

fn message(state: &State, with_bundle: bool) -> Option<Message> {
    let view = state.view.as_ref()?;
    Some(Message {
        version: view.version,
        agreement: view.agreement,
        bundle: with_bundle
            .then(|| state.saved.joined.as_ref().map(|j| j.mesh.bundle().clone()))
            .flatten(),
        removed: None,
    })
}

fn sync_with(server_id: &str) -> Result<()> {
    let mut with_bundle = false;
    for _ in 0..3 {
        let (pair, backup, me, ask) = {
            let guard = mesh();
            let state = guard.as_ref().context("No mesh.")?;
            let member = state
                .view
                .as_ref()
                .and_then(|v| v.member(server_id))
                .context("Not in the mesh.")?;
            let (pair, backup) = state.pair_with(&member.end).context("No mesh.")?;
            let me = state.saved.joined.as_ref().map(|j| j.me.clone());
            (
                pair,
                backup,
                me.context("No mesh.")?,
                message(state, with_bundle).context("No mesh.")?,
            )
        };
        let pair = super::pairs::for_tests_block_direct(pair, &me)?;
        let (route, reply) =
            ghostex_pair_route::exchange_mesh(&pair, &me, &serde_json::to_vec(&ask)?, backup)?;
        let reply: Message = serde_json::from_slice(&reply).context("Unreadable mesh reply.")?;
        if let Some(removal) = reply.removed {
            return take_in(
                server_id,
                &Bundle {
                    log: vec![],
                    removals: vec![removal],
                },
            );
        }
        if let Some(bundle) = &reply.bundle {
            take_in(server_id, bundle)?;
        }
        if hear(
            server_id,
            reply.agreement,
            reply.version,
            route == Route::Direct,
        ) {
            return Ok(());
        }
        with_bundle = true;
    }
    Ok(())
}

/// Notes what `server_id` last said. Returns whether the two copies are alike.
fn hear(server_id: &str, agreement: Id, version: Id, direct: bool) -> bool {
    let mut guard = mesh();
    let Some(state) = guard.as_mut() else {
        return true;
    };
    state.heard.insert(
        server_id.to_owned(),
        Heard {
            at_ms: now_ms(),
            agreement,
            direct,
        },
    );
    state.view.as_ref().is_none_or(|v| v.version == version)
}

/// Answers another computer's round. `sender` holds the link's certificate, in or removed.
pub(in crate::connected_computers) fn answer(
    id: &Id,
    sender: &str,
    request: &[u8],
) -> Result<Vec<u8>> {
    let mut request: Message =
        serde_json::from_slice(request).context("Unreadable mesh message.")?;
    {
        let guard = mesh();
        let state = guard.as_ref().context("No mesh.")?;
        let view = state.view.as_ref().context("No mesh.")?;
        // Nothing a removed computer sends is read.
        if let Some(gone) = view
            .farewells
            .get(id)
            .filter(|_| !view.links.contains_key(id))
        {
            let joined = state.saved.joined.as_ref().context("No mesh.")?;
            let reply = Message {
                version: Id::default(),
                agreement: Id::default(),
                bundle: None,
                removed: joined.mesh.removal_of(gone).cloned(),
            };
            return Ok(serde_json::to_vec(&reply)?);
        }
        view.links.get(id).context("Not in the mesh.")?;
    }
    if let Some(removal) = request.removed.take() {
        request
            .bundle
            .get_or_insert_default()
            .removals
            .push(removal);
    }
    if let Some(bundle) = &request.bundle {
        take_in(sender, bundle)?;
    }
    let mut guard = mesh();
    let state = guard.as_mut().context("No mesh.")?;
    let alike = state
        .view
        .as_ref()
        .is_some_and(|v| v.version == request.version);
    // Which way it came isn't known here, so keep what this computer's own round found.
    let direct = state.heard.get(sender).is_none_or(|h| h.direct);
    state.heard.insert(
        sender.to_owned(),
        Heard {
            at_ms: now_ms(),
            agreement: request.agreement,
            direct,
        },
    );
    let reply = message(state, !alike).context("No mesh.")?;
    Ok(serde_json::to_vec(&reply)?)
}

/// A last message over a link that is about to be gone here.
pub(super) struct LastWords {
    me: Identity,
    pair: Pair,
    backup: bool,
    message: Message,
}

impl LastWords {
    pub(super) fn say(self) {
        if let (Ok(pair), Ok(message)) = (
            super::pairs::for_tests_block_direct(self.pair, &self.me),
            serde_json::to_vec(&self.message),
        ) {
            let _ = ghostex_pair_route::exchange_mesh(&pair, &self.me, &message, self.backup);
        }
    }

    /// `joined`'s signed removal of `gone`, for `gone` itself.
    fn removal(joined: &Joined, gone: &End) -> Option<Self> {
        Some(Self {
            me: joined.me.clone(),
            pair: joined.mesh.link(&joined.me.public, gone),
            backup: false,
            message: Message {
                version: joined.mesh.version(),
                agreement: joined.mesh.agreement(),
                bundle: None,
                removed: Some(joined.mesh.removal_of(gone)?.clone()),
            },
        })
    }

    /// The list without this computer, for `other`.
    fn leaving(joined: &Joined, other: &End) -> Self {
        Self {
            me: joined.me.clone(),
            pair: joined.mesh.link(&joined.me.public, other),
            backup: joined.mesh.has_backup(&joined.me.public, other),
            message: Message {
                version: joined.mesh.version(),
                agreement: joined.mesh.agreement(),
                bundle: Some(joined.mesh.bundle().clone()),
                removed: None,
            },
        }
    }
}

/// Merges what another computer sent and follows the change.
fn take_in(from: &str, bundle: &Bundle) -> Result<()> {
    let mut guard = mesh();
    let state = guard.as_mut().context("No mesh.")?;
    let mut next = state.saved.clone();
    let joined = next.joined.as_mut().context("No mesh.")?;
    let changes = joined.mesh.merge(bundle);
    if !changes.changed {
        return Ok(());
    }
    let sender = state
        .view
        .as_ref()
        .and_then(|v| v.member(from))
        .map_or_else(|| from.to_owned(), |m| m.end.name.clone());
    let (after, notes) = follow(state, next)?;
    let paths = state.paths.clone();
    drop(guard);
    for note in notes {
        crate::audit::record(
            crate::audit::Action::new("computers.mesh", format!("{note} (heard from {sender})")),
            crate::audit::Actor::Ghostex,
            crate::audit::Outcome::Done,
            None,
        );
    }
    after.run(&paths);
    Ok(())
}

/// Settles what a new list means here: who is cut off, who is let back, and whether this computer
/// is still in. Returns what to do next and lines for the security log.
pub(super) fn follow(state: &mut State, mut next: Saved) -> Result<(After, Vec<String>)> {
    let mut notes = vec![];
    let mut cut_off = vec![];
    let mut last_words = vec![];
    if let Some(joined) = &next.joined {
        let members = joined.mesh.members();
        let current: BTreeSet<_> = members.iter().map(|m| m.end.server_id.clone()).collect();
        let known: BTreeSet<_> = state
            .view
            .iter()
            .flat_map(|v| &v.members)
            .map(|m| m.end.server_id.clone())
            .collect();
        if !members.iter().any(|m| m.end == joined.me.public) {
            last_words.extend(
                members
                    .iter()
                    .map(|other| LastWords::leaving(joined, &other.end)),
            );
            // Dropping the key is what makes this final: nobody can use this membership again.
            next.joined = None;
            next.wanted.clear();
            next.was_removed = true;
            notes.push("This computer was removed from the mesh".to_owned());
        } else {
            for end in joined.mesh.removed_ends() {
                if current.contains(&end.server_id) || end.server_id == state.server_id {
                    continue;
                }
                let blocked = next.blocked.get(&end.server_id).map(|b| b.why);
                // One the owner allowed again after an earlier removal stays allowed.
                let news = state
                    .saved
                    .joined
                    .as_ref()
                    .is_none_or(|before| !before.mesh.is_removed(&end));
                if news && blocked != Some(Block::Removed) {
                    notes.push(format!("{} was removed from the mesh", end.name));
                    cut_off.push(end.server_id.clone());
                    last_words.extend(LastWords::removal(joined, &end));
                    next.blocked.insert(
                        end.server_id.clone(),
                        Blocked {
                            name: end.name.clone(),
                            why: Block::Removed,
                        },
                    );
                }
            }
            next.blocked
                .retain(|id, b| b.why != Block::Removed || !current.contains(id));
            for member in &members {
                next.wanted.remove(&member.end.server_id);
                if !known.contains(&member.end.server_id) && member.end.server_id != state.server_id
                {
                    notes.push(format!("{} joined the mesh", member.end.name));
                }
            }
        }
    }
    let mut after = state.commit(next)?;
    after.cut_off = cut_off;
    after.last_words = last_words;
    Ok((after, notes))
}

impl Closed {
    /// The word the Devices page reads.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::NotInMesh => "notInMesh",
            Self::Unset => "unset",
            Self::OffHere => "offHere",
            Self::OffThere => "offThere",
            Self::Vetoed => "vetoed",
            Self::Checking => "checking",
        }
    }
}
