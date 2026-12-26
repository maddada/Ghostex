//! Taking a phone out on all of the user's computers, and which of them it can still use.
//!
//! CDXC:RemotePairing 2026-12-26 DECISION:
//! A phone removed on any computer is out on all of them, whatever was off, taken out or connected
//! again, until somebody approves it anew by hand (W928). After Remove, one line names each
//! computer that is still open and what to do there.
//! SEE-ALSO: the marks in packages/pair-route/src/phones.rs, phone_rows.rs, which follows them.
use super::{
    file, mesh, phone_rows,
    phones::{now, Book, Left, Removed},
    sync, State, BROKEN,
};
use crate::paths::GxserverPaths;
use anyhow::{ensure, Result};
use ghostex_pair_route::phones::{out_id, short_key};
use serde_json::{json, Value};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

/// How long Remove waits for the computers that are on.
const WAITS: Duration = Duration::from_secs(5);
/// Once this computer is out itself nobody tells it any more that a phone is gone, so what it knew
/// last is said for so long.
const LEFT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Somebody removed the phone with this device key here: it is out on all of the computers.
pub(crate) fn phone_removed(paths: &GxserverPaths, key: &str, name: &str) -> Result<()> {
    let saved = {
        let mut guard = mesh();
        match guard.as_mut() {
            Some(state) => {
                let alone = state.mesh().is_none();
                // One that never was in a mesh has nobody to tell.
                (alone && !state.phones.was_in_a_mesh()) || state.phones.take_out(key, name, alone)
            }
            // The list of computers can't be read. The others hear of it once it can.
            None => {
                let broken = BROKEN.load(Ordering::SeqCst) || file(paths).is_file();
                let mut book = Book::load(paths);
                (!broken && !book.was_in_a_mesh()) || book.take_out(key, name, !broken)
            }
        }
    };
    phone_rows::wake();
    sync::wake();
    ensure!(
        saved,
        "{name} is removed here. Make room on the disk, so your other computers hear of it, too."
    );
    Ok(())
}

/// Somebody paired the phone with this device key with this computer.
pub(crate) fn phone_paired(paths: &GxserverPaths, key: &str) {
    let mut guard = mesh();
    match guard.as_mut() {
        Some(state) => state.phones.paired_again(key),
        None => Book::load(paths).paired_again(key),
    }
}

/// A computer a removed phone can still use.
struct Open {
    name: String,
    /// The word the apps know: what is still missing there.
    why: &'static str,
    /// Whether it said that itself. Otherwise the phone may be there or not.
    sure: bool,
}

const SOON: &str = "soon";

impl State {
    /// The computers where the phone with this device key isn't out yet.
    fn open_to(&self, key: &str) -> Vec<Open> {
        let (Some(mesh), Some(view)) = (self.mesh(), &self.view) else {
            return vec![];
        };
        let marks = self.phones.phones().outs(key).cloned().unwrap_or_default();
        let (out, key) = (out_id(key, &marks), short_key(key));
        let others = mesh.members().iter().filter(|m| m.id != view.me);
        let mut open: Vec<Open> = others
            .filter_map(|m| {
                let note = self.phones.notes().get(&m.id);
                let waits = match (self.phones.is_older(&m.id), self.online(&m.id)) {
                    (true, _) => "update",
                    (false, true) => SOON,
                    (false, false) => "offline",
                };
                let (why, sure) = match note {
                    Some(note) if note.lines.contains(&key) => ("click", true),
                    Some(note) if note.outs.contains(&out) => return None,
                    Some(note) if note.paired.contains(&key) => (waits, true),
                    // It may have let the phone in after it said so.
                    _ => (waits, false),
                };
                Some(Open {
                    name: m.member.end.name.clone(),
                    why,
                    sure,
                })
            })
            .collect();
        open.sort_by_key(|one| (!one.sure, one.name.to_lowercase()));
        open
    }

    /// Forgets the removed phones that are out everywhere, or in again. A computer counts until it
    /// has followed or is out itself.
    pub(super) fn drop_closed(&mut self) {
        let there = |(key, removed): (&String, &Removed)| {
            let open = match self.mesh() {
                Some(_) => self
                    .open_to(key)
                    .into_iter()
                    .map(|one| Left {
                        name: one.name,
                        sure: one.sure,
                    })
                    .collect(),
                None if now().saturating_sub(removed.at_ms) < LEFT_MS => removed.open.clone(),
                None => vec![],
            };
            let kept = !open.is_empty() && !self.phones.phones().is_live(key);
            kept.then(|| (key.clone(), open))
        };
        let kept = self.phones.removed().iter().filter_map(there).collect();
        self.phones.keep_removed(kept);
    }
}

/// The phones removed here, each with the computers it can still use.
pub(crate) fn still_open() -> Vec<Value> {
    let guard = mesh();
    let Some(state) = guard.as_ref() else {
        return vec![];
    };
    let removed = state.phones.removed().iter();
    let mut all: Vec<_> = removed
        .filter(|(key, _)| !state.phones.phones().is_live(key))
        .filter_map(|(key, removed)| {
            let at: Vec<Value> = match state.mesh() {
                Some(_) => state
                    .open_to(key)
                    .into_iter()
                    .filter(|one| one.sure || one.why != SOON)
                    .map(|one| json!({"name":one.name,"why":one.why,"sure":one.sure}))
                    .collect(),
                // This computer is out by now, so its Remove doesn't get there any more.
                None => (removed.open.iter())
                    .map(|one| json!({"name":one.name,"why":"there","sure":one.sure}))
                    .collect(),
            };
            (!at.is_empty()).then(|| (removed.at_ms, json!({"phone":removed.name,"at":at})))
        })
        .collect();
    all.sort_by_key(|(at_ms, _)| std::cmp::Reverse(*at_ms));
    all.into_iter().map(|(_, one)| one).collect()
}

/// Gives the computers that are on a moment to follow the removal of the phone with this key.
pub(crate) fn wait_for_the_others(key: &str) {
    let until = Instant::now() + WAITS;
    let waits = || {
        let guard = mesh();
        guard
            .as_ref()
            .is_some_and(|state| state.open_to(key).iter().any(|one| one.why == SOON))
    };
    while waits() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Whether this computer is in a mesh with others: a phone removed here is out there, too.
pub(crate) fn has_others() -> bool {
    let guard = mesh();
    let mesh = guard.as_ref().and_then(State::mesh);
    mesh.is_some_and(|mesh| mesh.members().len() > 1)
}

/// Whether the phone with this device key signs in to another of the computers with an SSH login of
/// its own, as that computer says.
pub(crate) fn has_own_login_elsewhere(key: &str) -> bool {
    let guard = mesh();
    let Some((state, mesh)) = guard.as_ref().and_then(|s| Some((s, s.mesh()?))) else {
        return false;
    };
    let (me, key) = (state.view.as_ref().map(|view| &view.me), short_key(key));
    let mut others = mesh.members().iter().filter(|m| Some(&m.id) != me);
    others.any(|m| {
        let note = state.phones.notes().get(&m.id);
        note.is_some_and(|note| note.own_login.contains(&key))
    })
}
