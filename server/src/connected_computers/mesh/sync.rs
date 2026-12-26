//! Keeping the copies alike: every computer asks every other one each minute, and at once after a
//! change. This is the only thing a mesh link carries while Agent access is off.
use super::{
    door::{self, MeshWays},
    easy, mesh, now_ms, phone_rows, phones, After, Block, Blocked, Closed, Heard, Id, Joined,
    Saved, State,
};
use anyhow::{Context, Result};
use ghostex_pair_route::{
    easy::Door,
    mesh::{Access, Bundle, Listed, MemberId},
    Identity, Pair, Route, Ways,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering},
        mpsc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(60);
/// After a start or sleep, the next few rounds come sooner while nobody answers.
const SOON: Duration = Duration::from_secs(10);
const SOON_TIMES: u32 = 6;
/// How often a computer that is out asks one of the others which phones were taken out: for a day.
const GOODBYES: u32 = 24 * 60;
/// A round older than this means the computer slept, or its clock moved.
pub(super) const STALE_MS: i64 = 4 * 60 * 1000;
/// The gap between two beats that means the computer slept (or its clock moved). A shorter sleep is
/// no worse than the time a change takes to arrive anyway.
const ASLEEP_MS: i64 = 15 * 1000;
/// How many computers are asked at once, and how long a round waits for the slow ones. Agents pass
/// only in a mesh this size or smaller, so ones that never answer can't keep others from being
/// asked.
const AT_ONCE: usize = 32;
const ROUND: Duration = Duration::from_secs(45);

/// Both copies' marks, and the records when they differ. A removed computer gets only the records
/// that say so.
#[derive(Serialize, Deserialize)]
pub(super) struct Message {
    version: Id,
    agreement: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) bundle: Option<Bundle>,
    #[serde(
        default,
        deserialize_with = "easy::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    easy: Option<easy::Part>,
    #[serde(
        default,
        deserialize_with = "easy::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    phones: Option<phones::Part>,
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
    let beating = std::thread::Builder::new()
        .name("gx-mesh-beat".into())
        .spawn(|| loop {
            beat();
            std::thread::sleep(Duration::from_secs(3));
        });
    if beating.is_err() {
        return STARTED.store(false, Ordering::SeqCst);
    }
    let spawned = std::thread::Builder::new()
        .name("gx-mesh".into())
        .spawn(|| {
            let (mut woke, mut soon) = (None, SOON_TIMES);
            loop {
                // Notices a sleep first, so this round counts as one from after it.
                beat();
                *DUE.lock().unwrap_or_else(|e| e.into_inner()) = false;
                // Right after waking the network may still be down, so it asks again soon, for a while.
                let since = mesh().as_ref().map(|state| state.unchecked);
                if since != woke {
                    (woke, soon) = (since, SOON_TIMES);
                }
                let every = if round() || soon == 0 {
                    EVERY
                } else {
                    soon -= 1;
                    SOON
                };
                let due = DUE.lock().unwrap_or_else(|e| e.into_inner());
                // Short waits, so a computer that slept through one checks soon after it wakes.
                let mut due = due;
                let mut waited = Duration::ZERO;
                while !*due && waited < every && !overslept() {
                    let step = Duration::from_secs(5);
                    due = RING
                        .wait_timeout(due, step)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                    waited += step;
                }
            }
        });
    if spawned.is_err() {
        STARTED.store(false, Ordering::SeqCst);
    }
}

/// When the beat last went, on the wall clock. 0 before the first.
static BEAT: AtomicI64 = AtomicI64::new(0);

/// Whether the computer has been awake since the last beat. No clock tells time asleep the same way
/// on every system, so a thread that should have run and didn't is the sign.
pub(super) fn awake() -> bool {
    let last = BEAT.load(Ordering::SeqCst);
    last == 0 || (0..=ASLEEP_MS).contains(&(now_ms() - last))
}

/// After sleep, what was checked before it no longer counts.
fn beat() {
    let mut guard = mesh();
    let slept = !awake();
    if let Some(state) = guard.as_mut().filter(|_| slept) {
        state.uncheck();
        door::try_again(None);
    }
    // Under the lock, so no call is let through between the two.
    BEAT.store(now_ms(), Ordering::SeqCst);
    drop(guard);
    if slept {
        wake();
    }
}

#[cfg(test)]
pub(super) fn beat_after_sleep_for_tests(seconds: i64) {
    BEAT.store(now_ms() - seconds * 1000, Ordering::SeqCst);
}
#[cfg(test)]
pub(super) fn beat_for_tests() {
    beat();
}
#[cfg(test)]
pub(super) fn no_beat_for_tests() {
    BEAT.store(0, Ordering::SeqCst);
}

fn overslept() -> bool {
    mesh()
        .as_ref()
        .is_some_and(|s| s.saved.joined.is_some() && !s.checked_lately())
}

/// Rounds that have read whom to ask.
#[cfg(test)]
pub(super) static ROUNDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Asks every other computer once. The ones heard from last come first, so strangers that never
/// answer don't hold the others up. Whether anybody answered, or there is nobody to ask.
pub(super) fn round() -> bool {
    let until = Instant::now() + ROUND;
    let (mut due, unchecked): (Vec<_>, u64) = {
        let guard = mesh();
        let Some(state) = guard.as_ref() else {
            return true;
        };
        let Some((view, mesh)) = state.view.as_ref().zip(state.mesh()) else {
            return true;
        };
        let others = mesh.members().iter().filter(|m| m.id != view.me);
        let due = others
            .map(|m| (state.heard.get(&m.id).map(|h| h.at_ms), m.id.clone()))
            .collect();
        (due, state.unchecked)
    };
    #[cfg(test)]
    ROUNDS.fetch_add(1, Ordering::SeqCst);
    tell_the_removed();
    due.sort();
    let (done, ended) = mpsc::channel();
    let (mut asking, mut answered, mut all_asked) = (0, due.is_empty(), true);
    loop {
        while asking < AT_ONCE {
            let Some((_, member)) = due.pop() else { break };
            let done = done.clone();
            let ask = move || {
                let answered = Asking::new(&member, until).is_some_and(|_asking| {
                    // Held until it has answered.
                    sync_with(&member).is_ok()
                });
                let _ = done.send(answered);
            };
            let thread = std::thread::Builder::new().name("gx-mesh-sync".into());
            if thread.spawn(ask).is_ok() {
                asking += 1;
            } else {
                all_asked = false;
            }
        }
        let left = until.saturating_duration_since(Instant::now());
        if asking == 0 {
            break;
        }
        let Ok(one) = ended.recv_timeout(left) else {
            break;
        };
        answered |= one;
        asking -= 1;
    }
    if let Some(state) = mesh().as_mut() {
        // This computer slept or joined again since: the round that `wake` asked for counts.
        if state.unchecked == unchecked && all_asked {
            state.checked_ms = Some(now_ms());
        }
        if super::BROKEN.load(Ordering::SeqCst) {
            state.save();
        }
    }
    if !all_asked {
        // Nothing counts until threads can be started again. Don't keep trying without a pause.
        std::thread::sleep(Duration::from_secs(5));
    }
    answered
}

/// Tells the computers that are out so, where only their door leads there and nobody answered yet.
fn tell_the_removed() {
    let owed = {
        let guard = mesh();
        let joined = guard.as_ref().and_then(|state| {
            let me = &state.saved.joined.as_ref()?.me;
            Some((me.clone(), state.easy.owed(), state.phones.last_part()))
        });
        joined
    };
    let Some((me, owed, out)) = owed else { return };
    for (id, owed) in owed {
        let (me, out) = (me.clone(), out.clone());
        let _ = std::thread::Builder::new()
            .name("gx-mesh-last".into())
            .spawn(move || {
                let Some(_asking) = Asking::new(&id, Instant::now()) else {
                    return;
                };
                let message = Message {
                    version: Id::default(),
                    agreement: Id::default(),
                    bundle: Some(owed.words.clone()),
                    easy: None,
                    phones: Some(out),
                };
                let ways = MeshWays::to_owed(&id, &owed);
                let Ok(message) = serde_json::to_vec(&message) else {
                    return;
                };
                if ghostex_pair_route::exchange_mesh(&owed.pair, &me, &message, false, &ways)
                    .is_ok()
                {
                    if let Some(state) = mesh().as_mut() {
                        state.easy.paid(&id);
                    }
                }
            });
    }
}

/// One conversation per computer, also when a slow one outlasts its round.
pub(super) struct Asking(MemberId);
static ASKING: Mutex<BTreeSet<MemberId>> = Mutex::new(BTreeSet::new());
impl Asking {
    /// Waits for an earlier one to end: its answer may be from before this round.
    pub(super) fn new(member: &str, until: Instant) -> Option<Self> {
        loop {
            let mut asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
            if asking.insert(member.to_owned()) {
                return Some(Self(member.to_owned()));
            }
            drop(asking);
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
impl Drop for Asking {
    fn drop(&mut self) {
        ASKING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

fn message(state: &State, with_bundle: bool) -> Option<Message> {
    let mesh = state.mesh()?;
    Some(Message {
        version: mesh.version(),
        // What isn't saved could be forgotten, so the others don't count this one as up to date.
        agreement: if super::BROKEN.load(Ordering::SeqCst) {
            Id::default()
        } else {
            mesh.agreement()
        },
        bundle: with_bundle.then(|| mesh.bundle()),
        easy: Some(state.easy.part(mesh, with_bundle)),
        phones: Some(state.phones.part(mesh, with_bundle)),
    })
}

/// Follows what `from` sent about Easy Connect. The records beside it were taken in before, so
/// they say who may sign it.
fn take_in_easy(from: &str, part: &easy::Part) {
    let Some((rules, doors)) = part.whole() else {
        return;
    };
    let turned = {
        let mut guard = mesh();
        let Some(state) = guard.as_mut() else { return };
        let was_on = state.easy_on();
        let member = state.mesh().and_then(|mesh| mesh.member(from));
        let Some(name) = member.map(|m| m.member.end.name.clone()) else {
            return;
        };
        let changed = state.with_easy(|easy, mesh| easy.merge(rules, doors, mesh, false));
        if changed != Some(true) {
            return;
        }
        let on = state.easy_on();
        (on != was_on).then_some((on, name))
    };
    door::wake();
    // The others hear it from here, too.
    wake();
    if let Some((on, name)) = turned {
        crate::audit::record(
            crate::audit::Action::new(
                "computers.mesh",
                format!(
                    "Easy Connect between your computers was turned {} (heard from {name})",
                    if on { "on" } else { "off" }
                ),
            ),
            crate::audit::Actor::Ghostex,
            crate::audit::Outcome::Done,
            None,
        );
    }
}

/// Follows which phones `from` says were taken out. Before the records beside it: they may say
/// that this computer, or `from`, is out as well, and nothing is heard from it after that.
fn take_in_outs(from: &str, part: Option<&phones::Part>) {
    hear_outs(part, |state| {
        state.mesh().and_then(|mesh| mesh.member(from)).is_some()
    });
}

fn hear_outs(part: Option<&phones::Part>, counts: impl FnOnce(&State) -> bool) {
    let Some(outs) = part.and_then(phones::Part::outs) else {
        return;
    };
    let changed = {
        let mut guard = mesh();
        let Some(state) = guard.as_mut().filter(|state| counts(state)) else {
            return;
        };
        state.phones.hear(outs)
    };
    if changed {
        phone_rows::wake();
        // The others hear it from here, too.
        wake();
    }
}

/// Follows what `from` sent about the user's phones, as [`take_in_easy`] does.
fn take_in_phones(from: &str, part: &phones::Part) {
    let Some((phones, hosts)) = part.whole() else {
        return;
    };
    let changed = {
        let mut guard = mesh();
        let Some(state) = guard.as_mut() else { return };
        if state.mesh().and_then(|mesh| mesh.member(from)).is_none() {
            return;
        }
        state.with_phones(|book, mesh| {
            let news = part
                .notes()
                .is_some_and(|all| book.take_in_notes(all, mesh));
            book.merge(phones, hosts, mesh) | news
        })
    };
    if changed == Some(true) {
        phone_rows::wake();
        // The others hear it from here, too.
        wake();
    }
}

fn sync_with(member: &str) -> Result<()> {
    let mut with_bundle = false;
    for _ in 0..3 {
        let (pair, backup, me, ask, peer_server_id, ways) = {
            let guard = mesh();
            let state = guard.as_ref().context("No other computers.")?;
            let joined = state.saved.joined.as_ref().context("No other computers.")?;
            let peer = joined
                .mesh
                .member(member)
                .context("Not one of your computers.")?;
            let (pair, backup) = state.pair_with(member).context("No other computers.")?;
            let ask = message(state, with_bundle).context("No other computers.")?;
            (
                pair,
                backup,
                joined.me.clone(),
                ask,
                peer.member.end.server_id.clone(),
                state.ways(member, true),
            )
        };
        let pair = super::pairs::for_tests_block_direct(pair, &me)?;
        let ask = serde_json::to_vec(&ask)?;
        let (route, reply) = ghostex_pair_route::exchange_mesh(&pair, &me, &ask, backup, &ways)?;
        ways.went(route);
        crate::connected_computers::reachability::record_success(
            &peer_server_id,
            crate::connected_computers::reachability::Route::Pair,
        );
        let reply: Message = serde_json::from_slice(&reply).context("Unreadable reply.")?;
        take_in_outs(member, reply.phones.as_ref());
        if let Some(bundle) = &reply.bundle {
            take_in(member, bundle)?;
        }
        if let Some(part) = &reply.easy {
            take_in_easy(member, part);
        }
        if let Some(part) = &reply.phones {
            take_in_phones(member, part);
        }
        let mut guard = mesh();
        let Some(state) = guard.as_mut() else {
            return Ok(());
        };
        let Some(mesh) = state.mesh().filter(|mesh| mesh.member(member).is_some()) else {
            return Ok(());
        };
        let version = mesh.version();
        state.phones.heard(member, reply.phones.is_some());
        state.heard.insert(
            member.to_owned(),
            Heard {
                at_ms: now_ms(),
                agreement: reply.agreement,
                route,
            },
        );
        // One from before it says nothing about Easy Connect.
        let same = |part| state.with_easy(|easy, mesh| easy.same(member, part, mesh));
        let same = reply.easy.as_ref().and_then(same) != Some(false);
        let alike = |part| state.with_phones(|book, mesh| book.same(part, mesh));
        let same = same && reply.phones.as_ref().and_then(alike) != Some(false);
        if version == reply.version && same {
            return Ok(());
        }
        with_bundle = true;
    }
    Ok(())
}

/// Answers another computer's round. The link's certificate says who asks, in or removed.
pub(in crate::connected_computers) fn answer(id: &Id, request: &[u8]) -> Result<Vec<u8>> {
    let sender = {
        let guard = mesh();
        let state = guard.as_ref().context("No other computers.")?;
        let (view, mesh) = state
            .view
            .as_ref()
            .zip(state.mesh())
            .context("No other computers.")?;
        // Nothing a removed computer sends is read.
        if let Some(gone) = view.farewells.get(id) {
            let records = mesh.removals_of(gone);
            return Ok(serde_json::to_vec(&Message {
                version: Id::default(),
                agreement: Id::default(),
                bundle: Some(Bundle { records }),
                easy: None,
                phones: Some(state.phones.last_part()),
            })?);
        }
        let (a, b) = view.links.get(id).context("Not one of your computers.")?;
        state
            .other_end(a, b)
            .context("Not one of your computers.")?
            .to_owned()
    };
    let request: Message = serde_json::from_slice(request).context("Unreadable message.")?;
    take_in_outs(&sender, request.phones.as_ref());
    if let Some(bundle) = &request.bundle {
        take_in(&sender, bundle)?;
    }
    if let Some(part) = &request.easy {
        take_in_easy(&sender, part);
    }
    if let Some(part) = &request.phones {
        take_in_phones(&sender, part);
    }
    door::try_again(Some(&sender));
    let mut guard = mesh();
    let state = guard.as_mut().context("No other computers.")?;
    let mesh = state.mesh().context("No other computers.")?;
    let sender_server_id = mesh
        .member(&sender)
        .context("Not one of your computers.")?
        .member
        .end
        .server_id
        .clone();
    let version = mesh.version();
    // Which way it came isn't known here, so keep what this computer's own round found.
    let route = state.heard.get(&sender).map(|h| h.route);
    state.phones.heard(&sender, request.phones.is_some());
    state.heard.insert(
        sender.clone(),
        Heard {
            at_ms: now_ms(),
            agreement: request.agreement,
            route: route.unwrap_or(Route::Direct),
        },
    );
    let same = |part| state.with_easy(|easy, mesh| easy.same(&sender, part, mesh));
    let same = request.easy.as_ref().and_then(same) != Some(false);
    let alike = |part| state.with_phones(|book, mesh| book.same(part, mesh));
    let same = same && request.phones.as_ref().and_then(alike) != Some(false);
    let mut reply =
        message(state, version != request.version || !same).context("No other computers.")?;
    if request.easy.is_none() {
        // One from before it: spared the bytes.
        reply.easy = None;
    }
    if request.phones.is_none() {
        reply.phones = None;
    }
    drop(guard);
    crate::connected_computers::reachability::record_success(
        &sender_server_id,
        crate::connected_computers::reachability::Route::Pair,
    );
    Ok(serde_json::to_vec(&reply)?)
}

/// A last message over a link that is about to be gone here.
pub(super) struct LastWords {
    pub(super) me: Identity,
    pub(super) pair: Pair,
    backup: bool,
    pub(super) message: Message,
    /// This computer is out, and they are for one that is in.
    goodbye: bool,
    /// The door of the computer they are for, when that is out now.
    pub(super) door: Option<(MemberId, Door)>,
    ways: MeshWays,
}

impl LastWords {
    #[cfg(test)]
    pub(super) fn bundle(&self) -> Option<&Bundle> {
        self.message.bundle.as_ref()
    }

    pub(super) fn say(self) {
        let said = || {
            let pair = super::pairs::for_tests_block_direct(self.pair.clone(), &self.me)?;
            let message = serde_json::to_vec(&self.message)?;
            ghostex_pair_route::exchange_mesh(&pair, &self.me, &message, self.backup, &self.ways)
        };
        if !self.goodbye {
            if said().is_err() {
                self.remember();
            }
            return;
        }
        // CDXC:RemotePairing 2026-12-26 WHY: this computer is out. An older one may have told it so
        // without the phones that were taken out, so every other one is asked for a day, until it
        // answers. In a mesh again, it hears of them there.
        for _ in 0..GOODBYES {
            if let Ok((_, reply)) = said() {
                let reply = serde_json::from_slice::<Message>(&reply).ok();
                hear_outs(reply.and_then(|reply| reply.phones).as_ref(), |_| true);
                return;
            }
            std::thread::sleep(EVERY);
            if mesh().as_ref().is_none_or(|state| state.mesh().is_some()) {
                return;
            }
        }
    }

    /// From `me`, in `joined`, to `other`. One that is out hears only of removals.
    fn new(state: &State, joined: &Joined, me: &str, other: &str) -> Option<Self> {
        let mesh = &joined.mesh;
        let (pair, backup) = mesh.link(me, other)?;
        let is_in = mesh.member(other).is_some();
        let bundle = if is_in {
            mesh.bundle()
        } else {
            Bundle {
                records: mesh.removals_of(other),
            }
        };
        Some(Self {
            me: joined.me.clone(),
            pair,
            backup: backup && is_in,
            message: Message {
                version: mesh.version(),
                agreement: mesh.agreement(),
                bundle: Some(bundle),
                easy: None,
                phones: Some(state.phones.last_part()),
            },
            goodbye: is_in && mesh.member(me).is_none(),
            door: (!is_in && !mesh.left_by_itself(other))
                .then(|| door_of(state, other))
                .flatten(),
            ways: state.ways(other, true),
        })
    }
}

/// The door of a computer that is about to be out.
fn door_of(state: &State, id: &str) -> Option<(MemberId, Door)> {
    Some((id.to_owned(), state.easy.doors().get(id)?))
}

/// To the computers that are out because the one that let them in was removed: the removals, which
/// say so. Nothing here knows them any more, so this is said over the link they had.
fn dropped_out(state: &State, before: &Joined, after: &Joined) -> Vec<LastWords> {
    let Some(me) = before.listed() else {
        return vec![];
    };
    let removals = || -> Vec<_> {
        let removed = after.mesh.removed();
        removed
            .flat_map(|(gone, _)| after.mesh.removals_of(gone))
            .collect()
    };
    before
        .mesh
        .members()
        .iter()
        .filter(|m| {
            after.mesh.member(&m.id).is_none()
                && !after.mesh.removed().any(|(gone, _)| gone == m.id)
        })
        .filter_map(|m| {
            Some(LastWords {
                me: before.me.clone(),
                pair: before.mesh.link(&me.id, &m.id)?.0,
                backup: false,
                message: Message {
                    version: after.mesh.version(),
                    agreement: after.mesh.agreement(),
                    bundle: Some(Bundle {
                        records: removals(),
                    }),
                    easy: None,
                    phones: Some(state.phones.last_part()),
                },
                goodbye: false,
                door: door_of(state, &m.id),
                ways: state.ways(&m.id, true),
            })
        })
        .collect()
}

/// Merges what another computer sent and follows the change. Checking signatures takes a while,
/// so it happens on a copy, outside the lock that every agent call asks. The sender may have been
/// removed since it was asked or let through, so that is checked again with each copy.
pub(super) fn take_in(from: &str, bundle: &Bundle) -> Result<()> {
    for _ in 0..5 {
        let mut merged = {
            let guard = mesh();
            let mesh = guard
                .as_ref()
                .and_then(State::mesh)
                .context("No other computers.")?;
            mesh.member(from).context("Not one of your computers.")?;
            mesh.clone()
        };
        let before = merged.version();
        if !merged.merge(bundle) {
            return Ok(());
        }
        let mut guard = mesh();
        let state = guard.as_mut().context("No other computers.")?;
        let mut next = state.saved.clone();
        let joined = next.joined.as_mut().context("No other computers.")?;
        if joined.mesh.id() != merged.id() || joined.mesh.version() != before {
            continue;
        }
        let sender = joined
            .mesh
            .member(from)
            .context("Not one of your computers.")?;
        let sender = sender.member.end.name.clone();
        joined.mesh = merged;
        let (after, notes) = follow(state, next);
        let paths = state.paths.clone();
        drop(guard);
        for note in notes {
            crate::audit::record(
                crate::audit::Action::new(
                    "computers.mesh",
                    format!("{note} (heard from {sender})"),
                ),
                crate::audit::Actor::Ghostex,
                crate::audit::Outcome::Done,
                None,
            );
        }
        after.run(&paths);
        return Ok(());
    }
    anyhow::bail!("Your computers are changing too fast.")
}

/// Settles what new records mean here: who is cut off, who is let back, and whether this computer
/// is still in. Returns what to do next and lines for the security log.
pub(super) fn follow(state: &mut State, mut next: Saved) -> (After, Vec<String>) {
    let (mut notes, mut cut_off, mut last_words) = (vec![], vec![], vec![]);
    let before = state.saved.joined.as_ref();
    let was_in: BTreeMap<&str, &Listed> = before
        .into_iter()
        .flat_map(|joined| joined.mesh.members())
        .map(|m| (m.member.end.server_id.as_str(), m))
        .collect();
    let (mut out, mut off) = (false, vec![]);
    if let Some(joined) = &next.joined {
        let mesh = &joined.mesh;
        let is_in: BTreeMap<&str, &Listed> = mesh
            .members()
            .iter()
            .map(|m| (m.member.end.server_id.as_str(), m))
            .collect();
        for (gone, member) in mesh.removed() {
            let (id, name) = (&member.end.server_id, &member.end.name);
            if is_in.contains_key(id.as_str()) || id == &state.server_id {
                continue;
            }
            // One the owner allowed again after an earlier removal stays allowed.
            let news = was_in.contains_key(id.as_str())
                || before.is_none_or(|b| !b.mesh.removed().any(|(old, _)| old == gone));
            if !news
                || next
                    .blocked
                    .get(id)
                    .is_some_and(|b| b.why == Block::Removed)
            {
                continue;
            }
            notes.push(format!("{name} was taken out on all your computers"));
            cut_off.push(id.clone());
            if let Some(me) = joined.listed() {
                last_words.extend(LastWords::new(state, joined, &me.id, gone));
            }
            next.blocked.insert(
                id.clone(),
                Blocked {
                    name: name.clone(),
                    why: Block::Removed,
                    cutting: Some(now_ms()),
                },
            );
        }
        let mine = joined.listed();
        out = mine.is_none();
        for id in was_in.keys() {
            let turned_off = is_in.get(id).is_some_and(|m| m.access == Access::Off);
            if (out || !is_in.contains_key(id)) && (state.is_off(id) || turned_off) {
                off.push((*id).to_owned());
            }
        }
        if let Some(before) = before {
            last_words.extend(dropped_out(state, before, joined));
        }
        if let Some(mine) = mine {
            // The switches speak for a computer that is in, once somebody has set them. One that
            // was removed is off there until an on signed by somebody who knew of every removal,
            // so an addition from a computer that is behind lifts nothing.
            next.blocked.retain(|id, block| {
                block.why == Block::Here
                    || mine.access == Access::Unset
                    || is_in
                        .get(id.as_str())
                        .is_none_or(|m| m.access == Access::Unset)
            });
            for (id, member) in &is_in {
                if *id != state.server_id && !was_in.contains_key(id) {
                    notes.push(format!(
                        "{} was connected to all your computers",
                        member.member.end.name
                    ));
                }
            }
        } else if let Some(me) = before.and_then(Joined::listed) {
            for other in mesh.members() {
                last_words.extend(LastWords::new(state, joined, &me.id, &other.id));
            }
        }
    }
    keep_off(state, &mut next, off);
    if out {
        // Dropping the key is what makes this final: nobody can use this membership again.
        next.leave();
        next.was_removed = true;
        notes.push("This computer was taken out of your computers".to_owned());
    }
    let mut after = state.commit(next);
    after.cut_off = cut_off;
    after.last_words = last_words;
    (after, notes)
}

/// An off switch outlives the mesh: once one of the two is out, no switch says so any more.
fn keep_off(state: &State, next: &mut Saved, servers: Vec<String>) {
    for id in servers {
        let name = state.called(&id).next().map(|m| &m.member.end.name);
        let Some(name) = name.filter(|_| id != state.server_id).cloned() else {
            continue;
        };
        let block = next.blocked.entry(id).or_insert(Blocked {
            name,
            why: Block::Off,
            cutting: None,
        });
        if block.why == Block::Here {
            block.why = Block::Off;
        }
    }
}

/// Drops this computer's own copy, whatever the others think.
pub(super) fn leave(state: &mut State) -> After {
    let mut next = state.saved.clone();
    keep_off(state, &mut next, state.all_off().into_iter().collect());
    next.leave();
    state.commit(next)
}

impl Closed {
    /// The word the Devices page reads.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::NotInMesh => "notInMesh",
            Self::Unset => "unset",
            Self::OffHere => "offHere",
            Self::OffThere => "offThere",
            Self::Here => "here",
            Self::Vetoed => "vetoed",
            Self::Unsure => "unsure",
            Self::Checking => "checking",
        }
    }
}
