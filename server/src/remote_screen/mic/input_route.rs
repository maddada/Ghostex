//! The computer listens to the phone by itself: from a viewer's press (or Keep on) until its last
//! word has been played, Ghostex Microphone is the computer's default input, and then the input
//! that was there at the press comes back.
//!
//! CDXC:RemoteScreen 2026-12-22 DECISION: Releasing Hold (or ending Keep on) must restore the computer's own microphone right away rather than waiting for the panel or connection to close. The input switches on each press and goes back as soon as the last word has been played (Keep on: when it is switched off). A press is an explicit user action, so it also switches when another input was picked earlier, and restores what was active at that press. When the phone disconnects it restores at once, and a reconnecting phone switches again on its next press instead of holding the input while idle. It also restores when the viewer loses control, the helper or gxserver stops, and on the next gxserver start after a crash; of two viewers the last one out restores; a view-only viewer never switches; when the previous input is gone, the computer gets the input it would pick itself (the built-in one).
//! CDXC:RemoteScreen 2026-12-22 WHY: being left on Ghostex Microphone for good is the worst this feature can do (the user sits in a call and nobody hears them), so the route is one small state machine with a last net instead of timers per event: claims are per connection (a dead socket of the same lease never ends its new socket's claim); only Core Audio's explicit no counts as "not switched", while a helper that ran out of time or crashed may have switched, so the record stays and a look decides; the record is dropped only when two looks a second apart agree (Restart sound and login answer an empty or partial list for a moment); an input picked at the Mac during a press is left alone when it ends; gxserver gives back as it stops and takes no claim after; and one driver looks again at every claim's end, after a try without a clear answer (1 s doubling to 30 s) and every 30 s on its own. A press switches through the running helper (`/audio-input`, milliseconds); only without one does a `--ghostex-input=` process do it.
//! SEE-ALSO: server/src/remote_screen/proxy.rs (`mi,1` claims, the helper's `micPlayedOut` ends the claim, `ma,1` only describes; one connection id per socket), server/src/server/foreground.rs (give back on stop), apps/screen-helper/src/main.rs (`--ghostex-input=`), apps/screen-helper/vendor/voxl-server-0.4.0/src/server.rs (`/audio-input`), apps/screen-helper/vendor/voxl-server-0.4.0/src/mic.rs (`micPlayedOut`, the first words held for a reader).
//!
//! # The route
//!
//! State: the claims (one per viewer connection: open, or ending at a moment), the connections
//! whose worker still runs, the record on disk (`previous`: the input to give back, `None` when
//! Ghostex Microphone was already the default), and whether Ghostex Microphone was seen as the
//! default while the current claims held ("confirmed"). "Unknown" means Core Audio could not
//! answer: an error, or no inputs or no default. A set request answers done, refused (Core Audio
//! said no) or unknown (the helper ran out of time, crashed or answered nothing readable).
//!
//! | Event | Condition | What happens |
//! |---|---|---|
//! | claim(conn) | gxserver is stopping | nothing switched; `failed` |
//! | claim(conn) | inputs unknown | the claim holds; `failed`; the switch is tried again (1 s doubling to 30 s) and the viewers are told when it comes |
//! | claim(conn) | Ghostex Microphone not listed | the claim holds; `noDevice` |
//! | describe (a panel opened) | | nothing switches; the viewer hears what the input is now, with `reason: onPress` |
//! | claim(conn) (a press) | default is Ghostex Microphone | confirmed; routed; a missing record is written with `previous: None` (picked by hand) |
//! | claim(conn) (a press) | default X, also picked meanwhile or while another phone talks | record `previous: X` (a record from before is stale), then set: done confirms; refused drops the record, `failed`; unknown keeps the record and looks again like inputs unknown |
//! | release(conn, grace) | the conn claimed | its claim ends at now + grace (the earlier end wins) |
//! | release(conn, grace) | the conn never claimed | nothing (another socket's claim is never touched) |
//! | disconnect(conn) | | release(conn) at once; the connection is gone (a phone that comes back takes the input again with its next press) |
//! | tick | an open claim without its connection | it ends now (last net) |
//! | tick | claims ended | they leave; the next end is the next wake |
//! | tick, claims hold | a switch without a clear answer is due | the claim row again; once it settles the viewers hear the outcome |
//! | tick, no claim left | no record | nothing |
//! | give back | inputs unknown | keep the record; try again (1 s doubling to 30 s; never while a claim holds) |
//! | give back | default Y not Ghostex Microphone, and Ghostex Microphone listed, or Y the previous input, or nothing to give back | settled when the next look, a second later, says the same: theirs stays; drop the record |
//! | give back | default ours, record `previous: None` | Ghostex Microphone stays; drop the record |
//! | give back | default ours, `previous` listed | set it, then the built-in input, then the others; refused moves on; done or unknown waits for the next look (never on to another input because of a timeout) |
//! | give back | default ours, `previous` gone | the built-in input, then the others in order; none takes it: keep the record and try again |
//! | give back | Ghostex Microphone gone (driver removed), `previous` listed | set it back over the computer's own pick |
//! | give back | Ghostex Microphone and `previous` both gone | try again; after an hour of that, the computer's own pick stays |
//! | gxserver start | | the first tick gives back what a crash or a hard stop left |
//! | gxserver stop | | every claim ends, no new claim switches; give back once; the record stays for the next start's look |
//! | every 30 s | | a tick (the last net) |

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

/// Ghostex Microphone's UID (`apps/desktop/native/macos/ghostex-microphone`).
pub(crate) const GHOSTEX_MIC_UID: &str = "com.madda.ghostex.microphone";
const RECORD_FILE_NAME: &str = "remote-screen-input-route.json";
/// For a proof without touching the real input: a JSON file standing in for Core Audio.
const FAKE_DEVICES_VARIABLE: &str = "GHOSTEX_REMOTE_SCREEN_FAKE_INPUTS";
/// Leaving the panel and coming straight back (Microphone, Freefall, Microphone) must not make
/// the input jump back and forth: an app that listens restarts on every change.
pub(crate) const LEAVE_GRACE: Duration = Duration::from_secs(2);
/// A press ended (`mi,0`): the helper's `micPlayedOut` gives the input back once the last word
/// was played; this is the net if that never comes (the longest hold and backlog fit well in it).
pub(crate) const PLAYED_OUT_NET: Duration = Duration::from_secs(10);
/// The driver looks again at least this often (the last net), and waits at most this long
/// between tries while Core Audio cannot answer.
const LAST_NET_PERIOD: Duration = Duration::from_secs(30);
const FIRST_RETRY: Duration = Duration::from_secs(1);
/// Two looks this far apart must agree before the record of what to give back goes.
const SETTLED_AFTER: Duration = Duration::from_secs(1);
/// How long after Core Audio loads it driver 1.0.1 lists Ghostex Microphone: the
/// `GHOSTEX_MIC_ARRIVAL_DELAY_MS` of `apps/desktop/native/macos/ghostex-microphone/
/// GhostexMicrophoneDriver.h`, kept equal by a check.
const GHOSTEX_MIC_ARRIVAL_DELAY_MS: u64 = 3000;
pub(crate) const GHOSTEX_MIC_ARRIVAL_DELAY: Duration =
    Duration::from_millis(GHOSTEX_MIC_ARRIVAL_DELAY_MS);
/// While Ghostex Microphone is missing the record stays at least this long, well past its
/// arrival.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: after a Core Audio restart (Restart sound, an update, a crash) the computer shows the user's own microphone for the 3 s before driver 1.0.1 lists Ghostex Microphone; dropping the record after 1 s would leave nobody to restore the input when Core Audio then makes Ghostex Microphone the default again. Its arrival and this wait are tied by `the_wait_for_ghostex_microphone_outlasts_its_arrival`.
const SETTLED_WHILE_MIC_MISSING: Duration =
    Duration::from_millis(2 * GHOSTEX_MIC_ARRIVAL_DELAY_MS + 2000);
/// With neither Ghostex Microphone nor the previous input there, the computer's own pick stays
/// after this long.
const GIVE_UP_WHEN_BOTH_GONE: Duration = Duration::from_secs(60 * 60);

/// One viewer WebSocket's claim key (a lease reconnecting gets a new one).
pub(crate) type ConnectionId = u64;

/// A view that would settle the give-back, and how long it must hold still before the record goes.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: Ghostex Microphone appearing or disappearing is a state change and restarts the settling wait, so its first appearance cannot drop the record before Core Audio has had a moment to make it the default. The next check is scheduled at the end of the wait rather than on a doubling backoff schedule so an 8 s wait lasts 8 s, not 15 s.
struct Settling {
    default_uid: Option<String>,
    ours_listed: bool,
    since: Instant,
    after: Duration,
}

static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

pub(crate) fn new_connection() -> ConnectionId {
    NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InputDevice {
    pub(crate) uid: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) built_in: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InputSnapshot {
    #[serde(default)]
    pub(crate) default: Option<InputDevice>,
    #[serde(default)]
    pub(crate) inputs: Vec<InputDevice>,
}

/// What a request to make an input the default came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SetOutcome {
    /// Core Audio took it.
    Done,
    /// Core Audio said no: nothing changed.
    Refused(String),
    /// No clear answer (the helper ran out of time, crashed or answered nothing readable): Core
    /// Audio may have taken it; only a look tells.
    Unknown(String),
}

/// Reads and sets the computer's default input.
pub(crate) trait InputDevices: Send + Sync {
    fn snapshot(&self) -> Result<InputSnapshot, String>;
    fn set_default(&self, uid: &str) -> SetOutcome;
}

/// What is on disk while Ghostex Microphone is the default because of a viewer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RouteRecord {
    /// The input to put back; `None` when Ghostex Microphone was already the default.
    previous: Option<InputDevice>,
    switched_at_ms: u64,
}

/// What a viewer is told after it opened its panel (`{"t":"micRoute"}`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RouteOutcome {
    /// Ghostex Microphone is the default input now.
    pub(crate) routed: bool,
    /// This request made it the default.
    pub(crate) switched: bool,
    /// The input that comes back afterwards.
    pub(crate) previous: Option<String>,
    /// The computer's default input now.
    pub(crate) current: Option<String>,
    /// Why it is not the default: `noDevice`, `failed`, `unsupported`, or `onPress` (a panel is
    /// open: it switches on the press).
    pub(crate) reason: Option<&'static str>,
}

impl RouteOutcome {
    pub(crate) fn to_message(&self) -> String {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Some(map) = value.as_object_mut() {
            map.insert("t".into(), Value::String("micRoute".into()));
        }
        value.to_string()
    }

    fn failed(current: Option<String>) -> Self {
        Self {
            current,
            reason: Some("failed"),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug)]
struct Claim {
    lease_id: String,
    /// `None` while it holds; when it ends otherwise.
    ends: Option<Instant>,
    /// The viewer's socket, for an outcome that comes after the claim's own answer.
    notify: Option<UnboundedSender<String>>,
}

/// What one try to give the input back came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GiveBack {
    /// Nothing was to give back, it is back, or the computer keeps an input picked meanwhile.
    Settled,
    /// Core Audio could not answer, took no input, or a look must confirm: try again.
    Later,
    /// Neither Ghostex Microphone nor the previous input is there: try again, but not for ever.
    BothGone,
}

/// The viewers' claims on the default input and the record of what to give back.
pub(crate) struct InputRoute {
    record_path: PathBuf,
    devices: Arc<dyn InputDevices>,
    claims: HashMap<ConnectionId, Claim>,
    connections: HashSet<ConnectionId>,
    /// Ghostex Microphone was seen as the default while the current claims held.
    confirmed: bool,
    /// A switch for the current claims without a clear answer: looked at again then.
    switch_at: Option<Instant>,
    switch_step: Duration,
    retry_at: Option<Instant>,
    retry_step: Duration,
    both_gone_since: Option<Instant>,
    /// What the first look that would settle the give-back saw, which must hold still for its wait.
    settling: Option<Settling>,
    /// gxserver is stopping: no claim switches any more.
    stopped: bool,
    /// When the last claim ended, for the log's time to give the input back.
    released_at: Option<Instant>,
}

impl InputRoute {
    pub(crate) fn new(record_path: PathBuf, devices: Arc<dyn InputDevices>) -> Self {
        Self {
            record_path,
            devices,
            claims: HashMap::new(),
            connections: HashSet::new(),
            confirmed: false,
            switch_at: None,
            switch_step: FIRST_RETRY,
            retry_at: None,
            retry_step: FIRST_RETRY,
            both_gone_since: None,
            settling: None,
            stopped: false,
            released_at: None,
        }
    }

    fn read_record(&self) -> Option<RouteRecord> {
        let text = std::fs::read_to_string(&self.record_path).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn write_record(&self, record: &RouteRecord) -> Result<(), String> {
        let text = serde_json::to_string(record).map_err(|e| e.to_string())?;
        if let Some(dir) = self.record_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("create state dir: {e}"))?;
        }
        let tmp = self.record_path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("write record: {e}"))?;
        std::fs::rename(&tmp, &self.record_path).map_err(|e| format!("write record: {e}"))
    }

    fn clear_record(&self) {
        let _ = std::fs::remove_file(&self.record_path);
    }

    /// Core Audio's answer, or `None` while it cannot tell.
    fn look(&self) -> Option<InputSnapshot> {
        match self.devices.snapshot() {
            Ok(snapshot) if snapshot.default.is_some() && !snapshot.inputs.is_empty() => {
                Some(snapshot)
            }
            Ok(_) => {
                note("Core Audio lists no inputs yet".into());
                None
            }
            Err(error) => {
                note(format!("cannot read the inputs ({error})"));
                None
            }
        }
    }

    /// The viewer connection `conn` (of lease `lease_id`) may talk now: its panel opened.
    #[cfg(test)]
    pub(crate) fn claim(&mut self, conn: ConnectionId, lease_id: &str) -> RouteOutcome {
        self.claim_with(conn, lease_id, None, Instant::now())
    }

    /// [`claim`](Self::claim), with the socket to tell a later outcome to.
    pub(crate) fn claim_with(
        &mut self,
        conn: ConnectionId,
        lease_id: &str,
        notify: Option<UnboundedSender<String>>,
        now: Instant,
    ) -> RouteOutcome {
        if self.stopped {
            return RouteOutcome::failed(None);
        }
        // Any claim still there, also this socket's own within its grace (a quick tab flip),
        // means Voice goes on; with none this is a new run, and what an earlier one saw is old.
        let ongoing = !self.claims.is_empty();
        if !ongoing {
            self.confirmed = false;
        }
        self.connections.insert(conn);
        self.claims.insert(
            conn,
            Claim {
                lease_id: lease_id.to_string(),
                ends: None,
                notify,
            },
        );
        self.retry_at = None;
        self.retry_step = FIRST_RETRY;
        self.both_gone_since = None;
        self.settling = None;
        self.switch(lease_id, now)
    }

    /// A viewer opened its panel: nothing switches before its press, and it hears what the input
    /// is now (`reason: onPress`), so it waits for no switch before a shortcut.
    pub(crate) fn describe(&self) -> RouteOutcome {
        let current = self.look().and_then(|snapshot| snapshot.default);
        RouteOutcome {
            routed: current.as_ref().is_some_and(|d| d.uid == GHOSTEX_MIC_UID),
            current: current.map(|d| d.name),
            reason: Some("onPress"),
            ..Default::default()
        }
    }

    /// Makes Ghostex Microphone the default for the claims that hold (the claim row of the table).
    fn switch(&mut self, lease_id: &str, now: Instant) -> RouteOutcome {
        let Some(snapshot) = self.look() else {
            self.switch_later(now);
            return RouteOutcome::failed(None);
        };
        let current = snapshot.default.clone();
        let current_name = current.as_ref().map(|d| d.name.clone());
        if !snapshot.inputs.iter().any(|d| d.uid == GHOSTEX_MIC_UID) {
            // Right after Core Audio starts, driver 1.0.1 lists it only a few seconds later: the
            // press switches once it is there.
            self.switch_later(now);
            return RouteOutcome {
                current: current_name,
                reason: Some("noDevice"),
                ..Default::default()
            };
        }
        if current.as_ref().is_some_and(|d| d.uid == GHOSTEX_MIC_UID) {
            self.confirmed = true;
            self.switch_at = None;
            let previous = match self.read_record() {
                Some(record) => record.previous,
                None => {
                    // Picked by hand before any viewer: nothing to give back afterwards.
                    let _ = self.write_record(&RouteRecord {
                        previous: None,
                        switched_at_ms: now_ms(),
                    });
                    None
                }
            };
            return RouteOutcome {
                routed: true,
                previous: previous.map(|d| d.name),
                current: current_name,
                ..Default::default()
            };
        }
        // A press is the user's own order: it switches also over an input picked meanwhile, and
        // what is there now comes back afterwards (a record from before is stale). Remember
        // first, then switch: a crash in between still finds what to give back.
        if let Err(error) = self.write_record(&RouteRecord {
            previous: current.clone(),
            switched_at_ms: now_ms(),
        }) {
            note(error);
            self.switch_at = None;
            return RouteOutcome::failed(current_name);
        }
        match self.devices.set_default(GHOSTEX_MIC_UID) {
            SetOutcome::Done => {
                // `now` is when the press (or the look that tried again) came: the time to switch.
                note(format!(
                    "default input now Ghostex Microphone for {lease_id} (was {}; {} ms)",
                    current_name.as_deref().unwrap_or("none"),
                    now.elapsed().as_millis()
                ));
                self.confirmed = true;
                self.switch_at = None;
                RouteOutcome {
                    routed: true,
                    switched: true,
                    previous: current_name,
                    current: Some("Ghostex Microphone".into()),
                    reason: None,
                }
            }
            SetOutcome::Refused(error) => {
                // Core Audio said no: not switched, so nothing to give back.
                self.clear_record();
                self.switch_at = None;
                note(format!("cannot switch ({error})"));
                RouteOutcome::failed(current_name)
            }
            SetOutcome::Unknown(error) => {
                // It may have switched: the record stays and the next look tells.
                note(format!(
                    "no clear answer to the switch ({error}); looking again"
                ));
                self.switch_later(now);
                RouteOutcome::failed(current_name)
            }
        }
    }

    fn switch_later(&mut self, now: Instant) {
        self.switch_at = Some(now + self.switch_step);
        self.switch_step = (self.switch_step * 2).min(LAST_NET_PERIOD);
    }

    /// Tells every holding viewer what the route did (after a switch that needed a second look).
    fn tell(&self, outcome: &RouteOutcome) {
        let message = outcome.to_message();
        for claim in self.claims.values() {
            if let Some(notify) = &claim.notify {
                let _ = notify.send(message.clone());
            }
        }
    }

    /// The connection's claim ends after `grace` unless it claims again before.
    pub(crate) fn release(&mut self, conn: ConnectionId, grace: Duration, now: Instant) {
        if let Some(claim) = self.claims.get_mut(&conn) {
            let deadline = now + grace;
            claim.ends = Some(claim.ends.map_or(deadline, |d| d.min(deadline)));
        }
    }

    /// The connection's worker ended (socket closed or the proxy task gone): its claim ends at
    /// once; a phone that comes back takes the input again with its next press.
    pub(crate) fn disconnect(&mut self, conn: ConnectionId, now: Instant) {
        self.release(conn, Duration::ZERO, now);
        self.connections.remove(&conn);
    }

    /// Moves the route on to `now` and says when to look again.
    pub(crate) fn tick(&mut self, now: Instant) -> Option<Instant> {
        for (conn, claim) in self.claims.iter_mut() {
            if claim.ends.is_none() && !self.connections.contains(conn) {
                note(format!(
                    "claim of {} outlived its connection",
                    claim.lease_id
                ));
                claim.ends = Some(now);
            }
        }
        let had_claims = !self.claims.is_empty();
        let last_end = self
            .claims
            .values()
            .filter_map(|claim| claim.ends)
            .filter(|deadline| *deadline <= now)
            .max();
        self.claims
            .retain(|_, claim| claim.ends.is_none_or(|deadline| deadline > now));
        if had_claims && self.claims.is_empty() {
            self.released_at = last_end;
        }
        if self.claims.is_empty() {
            self.confirmed = false;
            self.switch_at = None;
            self.switch_step = FIRST_RETRY;
            if self.retry_at.is_none_or(|at| at <= now) {
                self.give_back_step(now);
            }
        } else if self.switch_at.is_some_and(|at| at <= now) {
            let lease = self
                .claims
                .values()
                .next()
                .map(|claim| claim.lease_id.clone())
                .unwrap_or_default();
            // The press still holds: its switch is tried again.
            let outcome = self.switch(&lease, now);
            if self.switch_at.is_none() {
                self.tell(&outcome);
            }
        }
        self.next_wake()
    }

    fn give_back_step(&mut self, now: Instant) {
        match self.give_back(now) {
            GiveBack::Settled => {
                self.retry_at = None;
                self.retry_step = FIRST_RETRY;
                self.both_gone_since = None;
            }
            outcome => {
                if outcome == GiveBack::BothGone {
                    let since = *self.both_gone_since.get_or_insert(now);
                    if now.duration_since(since) >= GIVE_UP_WHEN_BOTH_GONE {
                        note("Ghostex Microphone and the previous input stayed away: the computer's own pick stays".into());
                        self.clear_record();
                        self.retry_at = None;
                        self.both_gone_since = None;
                        return;
                    }
                }
                // A view that must hold still is looked at again when its wait ends.
                let next = now + self.retry_step;
                self.retry_at = Some(
                    self.settling
                        .as_ref()
                        .map_or(next, |s| next.min(s.since + s.after)),
                );
                self.retry_step = (self.retry_step * 2).min(LAST_NET_PERIOD);
            }
        }
    }

    fn next_wake(&self) -> Option<Instant> {
        [
            self.claims.values().filter_map(|claim| claim.ends).min(),
            self.retry_at,
            self.switch_at,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// gxserver stops: every claim ends, no claim switches any more, and the input goes back now
    /// if it can (the next start's first look confirms it).
    pub(crate) fn shutdown(&mut self) {
        self.stopped = true;
        if !self.claims.is_empty() {
            self.released_at = Some(Instant::now());
        }
        self.claims.clear();
        self.connections.clear();
        self.switch_at = None;
        if self.give_back(Instant::now()) != GiveBack::Settled {
            note("stopping before the input is confirmed back; the next start looks".into());
        }
    }

    /// One try to give back the remembered input (no claim holds).
    fn give_back(&mut self, now: Instant) -> GiveBack {
        let Some(record) = self.read_record() else {
            self.settling = None;
            return GiveBack::Settled;
        };
        let Some(snapshot) = self.look() else {
            self.settling = None;
            return GiveBack::Later;
        };
        let listed = |uid: &str| snapshot.inputs.iter().any(|d| d.uid == uid);
        let ours_listed = listed(GHOSTEX_MIC_UID);
        let default_uid = snapshot.default.as_ref().map(|d| d.uid.clone());
        let default_is_ours = default_uid.as_deref() == Some(GHOSTEX_MIC_UID);
        let previous_uid = record.previous.as_ref().map(|d| d.uid.clone());
        let nothing_to_do = !default_is_ours
            && (ours_listed || previous_uid.is_none() || default_uid == previous_uid);
        if nothing_to_do {
            // Somebody picked it, it is the previous input again, or there is nothing to give
            // back: settled once a second look agrees (Core Audio starting lists a partial set).
            let name = snapshot
                .default
                .as_ref()
                .map_or("another input".to_string(), |d| d.name.clone());
            // Without Ghostex Microphone, Core Audio may make it the default again when it
            // arrives: the record stays well past that.
            let after = if ours_listed {
                SETTLED_AFTER
            } else {
                SETTLED_WHILE_MIC_MISSING
            };
            return self.settle_when_it_holds(default_uid, ours_listed, &name, after, now);
        }
        self.settling = None;
        let Some(previous) = record.previous else {
            // Ghostex Microphone was the default before the first viewer came: it stays.
            self.clear_record();
            return GiveBack::Settled;
        };
        if !ours_listed {
            // Ghostex Microphone went away (driver removed) and the computer picked an input
            // itself: the previous one goes back over that pick.
            if !listed(&previous.uid) {
                return GiveBack::BothGone;
            }
            return self.set_first(std::slice::from_ref(&previous));
        }
        // Ghostex Microphone is the default: the previous input, else (gone) the built-in one,
        // else any other.
        let mut candidates = Vec::new();
        if listed(&previous.uid) {
            candidates.push(previous.clone());
        }
        let others = snapshot
            .inputs
            .iter()
            .filter(|d| d.uid != GHOSTEX_MIC_UID && d.uid != previous.uid);
        candidates.extend(others.clone().filter(|d| d.built_in).cloned());
        candidates.extend(others.filter(|d| !d.built_in).cloned());
        self.set_first(&candidates)
    }

    fn settle_when_it_holds(
        &mut self,
        default_uid: Option<String>,
        ours_listed: bool,
        name: &str,
        after: Duration,
        now: Instant,
    ) -> GiveBack {
        match &self.settling {
            Some(seen) if seen.default_uid == default_uid && seen.ours_listed == ours_listed => {
                if now.duration_since(seen.since) >= after {
                    note(format!("{name} is the input; nothing more to give back"));
                    self.settling = None;
                    self.clear_record();
                    GiveBack::Settled
                } else {
                    GiveBack::Later
                }
            }
            _ => {
                self.settling = Some(Settling {
                    default_uid,
                    ours_listed,
                    since: now,
                    after,
                });
                GiveBack::Later
            }
        }
    }

    /// Sets the first input Core Audio takes. Done or no clear answer waits for the next look;
    /// only a refusal moves on to the next input.
    fn set_first(&self, candidates: &[InputDevice]) -> GiveBack {
        for device in candidates {
            match self.devices.set_default(&device.uid) {
                SetOutcome::Done => {
                    match self.released_at {
                        Some(at) => note(format!(
                            "default input back to {} ({} ms after the last claim ended)",
                            device.name,
                            at.elapsed().as_millis()
                        )),
                        None => note(format!("default input back to {}", device.name)),
                    }
                    return GiveBack::Later;
                }
                SetOutcome::Unknown(error) => {
                    note(format!(
                        "no clear answer putting {} back ({error}); looking again",
                        device.name
                    ));
                    return GiveBack::Later;
                }
                SetOutcome::Refused(error) => {
                    note(format!("cannot put {} back ({error})", device.name))
                }
            }
        }
        GiveBack::Later
    }
}

/// One line in the helper's log, which is where a Remote screen bug report looks.
fn note(line: String) {
    super::super::helper::trail(&format!("input route: {line}"));
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Core Audio through the helper, which links Core Audio so gxserver does not (same reason as
/// `mic/macos.rs` `probe_coreaudio_devices`): the running helper answers in milliseconds
/// (`/audio-input`), so a press switches at once; without one (gxserver start, a helper that
/// died) a `ghostex-screen --ghostex-input=` process does.
struct HelperInputDevices;

/// One request to the running helper's `/audio-input` on this computer: `GET`, or `POST` with
/// `body`. Blocking on purpose: the route runs on blocking threads, never on the async ones.
fn audio_input_request(
    port: u16,
    password: &str,
    body: Option<&Value>,
) -> Result<(u16, Vec<u8>), AskError> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .map_err(|e| AskError::NotReached(format!("connect helper: {e}")))?;
    audio_input_exchange(stream, password, body).map_err(AskError::Unfinished)
}

/// Why a request to the running helper gave no answer.
#[derive(Debug)]
enum AskError {
    /// No connection (refused or out of time): the helper never got the request.
    NotReached(String),
    /// Connected: the helper may have done what it was asked.
    Unfinished(String),
}

impl std::fmt::Display for AskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotReached(error) | Self::Unfinished(error) => f.write_str(error),
        }
    }
}

fn audio_input_exchange(
    mut stream: std::net::TcpStream,
    password: &str,
    body: Option<&Value>,
) -> Result<(u16, Vec<u8>), String> {
    use base64::Engine as _;
    use std::io::{Read, Write};
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let auth = base64::engine::general_purpose::STANDARD.encode(format!(":{password}"));
    let payload = body.map(Value::to_string).unwrap_or_default();
    let request = format!(
        "{} /audio-input HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Basic {auth}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        if body.is_some() { "POST" } else { "GET" },
        payload.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("write helper: {e}"))?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|e| format!("read helper: {e}"))?;
    let head_end = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no answer from the helper")?;
    let head = String::from_utf8_lossy(&response[..head_end]).to_ascii_lowercase();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or("no status from the helper")?;
    let mut rest = &response[head_end + 4..];
    if !head.contains("transfer-encoding: chunked") {
        return Ok((status, rest.to_vec()));
    }
    let mut body = Vec::new();
    loop {
        let line_end = rest
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or("a cut chunk")?;
        let size_text = String::from_utf8_lossy(&rest[..line_end]);
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "a bad chunk size")?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok((status, body));
        }
        if rest.len() < size {
            return Err("a cut chunk".into());
        }
        body.extend_from_slice(&rest[..size]);
        rest = rest.get(size + 2..).unwrap_or(&[]);
    }
}

impl HelperInputDevices {
    /// The running helper's answer; `Ok(None)` when none runs or it has no `/audio-input`.
    fn ask_running(body: Option<&Value>) -> Result<Option<Value>, AskError> {
        let Some(target) = super::super::helper::active_target() else {
            return Ok(None);
        };
        let (status, bytes) = audio_input_request(target.port, &target.password, body)?;
        match status {
            200 => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| AskError::Unfinished(e.to_string())),
            404 => Ok(None),
            other => Err(AskError::Unfinished(format!(
                "the running helper answered {other}"
            ))),
        }
    }

    fn run(arg: &str) -> Result<Value, String> {
        use crate::platform::process::{background_command, run_bounded, Keep, RunLimits};
        let binary = super::super::helper::helper_binary().ok_or("no screen helper")?;
        let mut cmd = background_command(&binary);
        cmd.arg(format!("--ghostex-input={arg}"));
        let output = run_bounded(
            cmd,
            RunLimits {
                timeout: Duration::from_secs(3),
                stdin: None,
                stdout: Keep::AtMost(64 * 1024),
                stderr: Keep::Head(256),
            },
        )
        .map_err(|e| format!("{e:?}"))?;
        if !output.status.success() {
            return Err(format!("helper exited with {}", output.status));
        }
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
    }
}

impl InputDevices for HelperInputDevices {
    fn snapshot(&self) -> Result<InputSnapshot, String> {
        let value = match Self::ask_running(None) {
            Ok(Some(value)) => value,
            Ok(None) => Self::run("get")?,
            Err(error) => {
                // A read changes nothing: a new helper process reads instead.
                note(format!(
                    "the running helper did not read the inputs ({error})"
                ));
                Self::run("get")?
            }
        };
        serde_json::from_value(value).map_err(|e| e.to_string())
    }

    fn set_default(&self, uid: &str) -> SetOutcome {
        // A request that did not finish (out of time, crashed, unreadable) may still have
        // switched: only the helper's own `{"ok":false}`, from Core Audio's answer, is a no, and
        // only a look tells otherwise (never a second request then). One that never reached the
        // running helper goes through a new helper process at once.
        let asked = Self::ask_running(Some(&serde_json::json!({ "set": uid })));
        let value = match asked {
            Ok(Some(value)) => value,
            Ok(None) | Err(AskError::NotReached(_)) => match Self::run(&format!("set:{uid}")) {
                Ok(value) => value,
                Err(error) => return SetOutcome::Unknown(error),
            },
            Err(error @ AskError::Unfinished(_)) => return SetOutcome::Unknown(error.to_string()),
        };
        match value.get("ok").and_then(Value::as_bool) {
            Some(true) => SetOutcome::Done,
            Some(false) => SetOutcome::Refused(
                value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("refused")
                    .to_string(),
            ),
            None => SetOutcome::Unknown("no answer in the helper's output".into()),
        }
    }
}

/// A JSON file standing in for Core Audio (`GHOSTEX_REMOTE_SCREEN_FAKE_INPUTS`), so the whole
/// path can be proven without changing the real default input.
struct FileInputDevices {
    path: PathBuf,
}

impl FileInputDevices {
    fn write_default(&self, uid: &str) -> Result<(), String> {
        let text = std::fs::read_to_string(&self.path).map_err(|e| e.to_string())?;
        let mut value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        value["default"] = Value::String(uid.to_string());
        let mut log = value
            .get("log")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        log.push(serde_json::json!({ "at": now_ms(), "default": uid }));
        value["log"] = Value::Array(log);
        // Whole or not at all, as Core Audio's default changes: a reader never sees it half written.
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, value.to_string()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}

impl InputDevices for FileInputDevices {
    fn snapshot(&self) -> Result<InputSnapshot, String> {
        let text = std::fs::read_to_string(&self.path).map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let inputs: Vec<InputDevice> = serde_json::from_value(
            value
                .get("inputs")
                .cloned()
                .unwrap_or(Value::Array(Vec::new())),
        )
        .map_err(|e| e.to_string())?;
        let default_uid = value.get("default").and_then(Value::as_str);
        Ok(InputSnapshot {
            default: inputs
                .iter()
                .find(|d| Some(d.uid.as_str()) == default_uid)
                .cloned(),
            inputs,
        })
    }

    fn set_default(&self, uid: &str) -> SetOutcome {
        match self.write_default(uid) {
            Ok(()) => SetOutcome::Done,
            Err(error) => SetOutcome::Unknown(error),
        }
    }
}

static ROUTE: OnceLock<Mutex<InputRoute>> = OnceLock::new();
/// Wakes the driver after a claim, a release or a disconnect.
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

fn route_supported() -> bool {
    cfg!(target_os = "macos") || std::env::var_os(FAKE_DEVICES_VARIABLE).is_some()
}

/// Sets up the route once gxserver knows its state folder and starts its driver, whose first
/// look gives back an input a crash or a hard stop left switched.
pub(crate) fn init(app_state_dir: &Path) {
    if !route_supported() {
        return;
    }
    let devices: Arc<dyn InputDevices> = match std::env::var_os(FAKE_DEVICES_VARIABLE) {
        Some(path) => Arc::new(FileInputDevices { path: path.into() }),
        None => Arc::new(HelperInputDevices),
    };
    let route = InputRoute::new(app_state_dir.join(RECORD_FILE_NAME), devices);
    if ROUTE.set(Mutex::new(route)).is_ok() {
        spawn_driver();
    }
}

/// Looks at every claim's end, after a try without a clear answer, and every 30 s (the last net).
fn spawn_driver() {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    runtime.spawn(async {
        loop {
            let next = tokio::task::spawn_blocking(|| {
                with_route(|route| route.tick(Instant::now())).flatten()
            })
            .await
            .ok()
            .flatten();
            let now = Instant::now();
            let until = next.map_or(now + LAST_NET_PERIOD, |at| at.min(now + LAST_NET_PERIOD));
            tokio::select! {
                () = tokio::time::sleep_until(until.into()) => {}
                () = WAKE.notified() => {}
            }
        }
    });
}

/// Tests: the route the proxy uses, over a JSON file standing in for Core Audio, with its driver.
#[cfg(test)]
pub(crate) fn install_file_route_for_test(record_path: PathBuf, devices_file: PathBuf) {
    let route = InputRoute::new(
        record_path,
        Arc::new(FileInputDevices { path: devices_file }),
    );
    let cell = ROUTE.get_or_init(|| Mutex::new(route_placeholder()));
    *cell.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = route;
    spawn_driver();
}

#[cfg(test)]
fn route_placeholder() -> InputRoute {
    InputRoute::new(
        PathBuf::new(),
        Arc::new(FileInputDevices {
            path: PathBuf::new(),
        }),
    )
}

fn with_route<T>(f: impl FnOnce(&mut InputRoute) -> T) -> Option<T> {
    if !route_supported() {
        return None;
    }
    let route = ROUTE.get()?;
    let mut guard = route
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(f(&mut guard))
}

/// Blocking (asks the helper): a viewer opened its panel; nothing switches before its press.
pub(crate) fn describe() -> RouteOutcome {
    with_route(|route| route.describe()).unwrap_or(RouteOutcome {
        reason: Some("unsupported"),
        ..Default::default()
    })
}

/// Blocking (asks the helper): the viewer connection `conn` pressed (or turned Keep on) with
/// control. `notify` is its socket, for an outcome that comes later.
pub(crate) fn claim(
    conn: ConnectionId,
    lease_id: &str,
    notify: Option<UnboundedSender<String>>,
) -> RouteOutcome {
    let outcome = with_route(|route| route.claim_with(conn, lease_id, notify, Instant::now()))
        .unwrap_or(RouteOutcome {
            reason: Some("unsupported"),
            ..Default::default()
        });
    WAKE.notify_one();
    outcome
}

/// The connection's last word was played (`micPlayedOut`, no grace), its press ended (the net,
/// [`PLAYED_OUT_NET`]), or it lost control or its lease: its claim ends after `grace`, and with
/// the last claim the input that was there at the press comes back.
pub(crate) fn release(conn: ConnectionId, grace: Duration) {
    with_route(|route| route.release(conn, grace, Instant::now()));
    WAKE.notify_one();
}

/// The connection's socket closed: its claim ends after the link-lost grace.
pub(crate) fn disconnect(conn: ConnectionId) {
    with_route(|route| route.disconnect(conn, Instant::now()));
    WAKE.notify_one();
}

/// Blocking (runs the helper): gxserver stops, so the input goes back now.
pub(crate) fn give_back_for_shutdown() {
    with_route(InputRoute::shutdown);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeDevices {
        state: Mutex<InputSnapshot>,
        sets: Mutex<Vec<String>>,
        refuse: Mutex<HashSet<String>>,
        /// The helper ran out of time after Core Audio took the request (it did switch).
        late: Mutex<HashSet<String>>,
        /// The helper ran out of time before Core Audio got the request (nothing switched).
        lost: Mutex<HashSet<String>>,
    }

    impl FakeDevices {
        fn with(inputs: &[(&str, &str, bool)], default: &str) -> Arc<Self> {
            let inputs: Vec<InputDevice> = inputs
                .iter()
                .map(|(uid, name, built_in)| InputDevice {
                    uid: uid.to_string(),
                    name: name.to_string(),
                    built_in: *built_in,
                })
                .collect();
            let default = inputs.iter().find(|d| d.uid == default).cloned();
            Arc::new(Self {
                state: Mutex::new(InputSnapshot { default, inputs }),
                ..Default::default()
            })
        }

        fn default_uid(&self) -> Option<String> {
            self.state
                .lock()
                .unwrap()
                .default
                .as_ref()
                .map(|d| d.uid.clone())
        }

        fn pick(&self, uid: &str) {
            let mut state = self.state.lock().unwrap();
            state.default = state.inputs.iter().find(|d| d.uid == uid).cloned();
        }

        fn unplug(&self, uid: &str) {
            let mut state = self.state.lock().unwrap();
            state.inputs.retain(|d| d.uid != uid);
            if state.default.as_ref().is_some_and(|d| d.uid == uid) {
                state.default = state.inputs.iter().find(|d| d.built_in).cloned();
            }
        }

        /// Core Audio restarting: no inputs, no default, until `back` is called.
        fn restart(&self) -> InputSnapshot {
            std::mem::take(&mut *self.state.lock().unwrap())
        }

        fn back(&self, saved: InputSnapshot) {
            *self.state.lock().unwrap() = saved;
        }
    }

    impl InputDevices for FakeDevices {
        fn snapshot(&self) -> Result<InputSnapshot, String> {
            Ok(self.state.lock().unwrap().clone())
        }

        fn set_default(&self, uid: &str) -> SetOutcome {
            if self.refuse.lock().unwrap().contains(uid) {
                return SetOutcome::Refused("refused".into());
            }
            if self.lost.lock().unwrap().contains(uid) {
                return SetOutcome::Unknown("TimedOut".into());
            }
            self.sets.lock().unwrap().push(uid.to_string());
            self.pick(uid);
            if self.late.lock().unwrap().contains(uid) {
                return SetOutcome::Unknown("TimedOut".into());
            }
            SetOutcome::Done
        }
    }

    const BUILT_IN: &str = "BuiltInMicrophoneDevice";
    const AIRPODS: &str = "airpods-uid";
    const USB: &str = "usb-mic-uid";

    fn mac() -> Arc<FakeDevices> {
        FakeDevices::with(
            &[
                (BUILT_IN, "MacBook Pro Microphone", true),
                (AIRPODS, "AirPods", false),
                (GHOSTEX_MIC_UID, "Ghostex Microphone", false),
            ],
            AIRPODS,
        )
    }

    fn route(devices: &Arc<FakeDevices>) -> (tempfile::TempDir, InputRoute) {
        let dir = tempfile::tempdir().unwrap();
        let route = InputRoute::new(dir.path().join(RECORD_FILE_NAME), devices.clone());
        (dir, route)
    }

    /// Runs the driver's ticks until nothing is left to wake for (or `limit` passes); returns
    /// the last moment it looked.
    fn run_until_quiet(route: &mut InputRoute, from: Instant, limit: Duration) -> Instant {
        let mut now = from;
        while let Some(next) = route.tick(now) {
            if next - from > limit {
                break;
            }
            now = next.max(now);
        }
        now
    }

    // claim rows

    #[test]
    fn claim_switches_and_leaving_puts_the_previous_input_back() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        let outcome = route.claim(1, "lease-1");
        assert!(outcome.routed && outcome.switched, "{outcome:?}");
        assert_eq!(outcome.previous.as_deref(), Some("AirPods"));
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        assert!(
            route.read_record().is_some(),
            "remembered on disk before the switch"
        );
        let now = Instant::now();
        route.release(1, LEAVE_GRACE, now);
        assert_eq!(
            route.tick(now + Duration::from_millis(500)),
            Some(now + LEAVE_GRACE)
        );
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        route.tick(now + LEAVE_GRACE);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        assert!(
            route.read_record().is_some(),
            "kept until a follow-up check confirms"
        );
        run_until_quiet(&mut route, now + LEAVE_GRACE, LAST_NET_PERIOD);
        assert!(route.read_record().is_none());
    }

    #[test]
    fn claim_while_core_audio_cannot_answer_switches_once_it_can() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        let saved = devices.restart();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let now = Instant::now();
        let outcome = route.claim_with(1, "lease-1", Some(tx), now);
        assert_eq!(outcome.reason, Some("failed"));
        assert!(route.read_record().is_none());
        assert_eq!(route.tick(now), Some(now + FIRST_RETRY), "looked at again");
        devices.back(saved);
        assert_eq!(route.tick(now + FIRST_RETRY), None);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        let told: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(told["t"], "micRoute");
        assert_eq!(told["routed"], true, "the phone hears the switch came");
    }

    /// The driver's arrival and the route's wait are one number, so they cannot drift apart.
    #[test]
    fn the_wait_for_ghostex_microphone_outlasts_its_arrival() {
        let header = include_str!(
            "../../../../apps/desktop/native/macos/ghostex-microphone/GhostexMicrophoneDriver.h"
        );
        let driver_ms: u64 = header
            .lines()
            .find_map(|line| {
                line.trim()
                    .strip_prefix("#define GHOSTEX_MIC_ARRIVAL_DELAY_MS")
            })
            .map(|value| value.trim().trim_end_matches('u').parse().unwrap())
            .expect("the driver header names its arrival delay");
        assert_eq!(GHOSTEX_MIC_ARRIVAL_DELAY, Duration::from_millis(driver_ms));
        assert!(SETTLED_WHILE_MIC_MISSING >= GHOSTEX_MIC_ARRIVAL_DELAY * 2);
        assert!(SETTLED_WHILE_MIC_MISSING > SETTLED_AFTER);
    }

    /// What Core Audio lists right after it restarts with driver 1.0.1 loaded: everything but
    /// Ghostex Microphone, which arrives a few seconds later, and the computer's own pick.
    fn without_ghostex_microphone(snapshot: &InputSnapshot, default: &str) -> InputSnapshot {
        let mut without = snapshot.clone();
        without.inputs.retain(|d| d.uid != GHOSTEX_MIC_UID);
        without.default = without.inputs.iter().find(|d| d.uid == default).cloned();
        without
    }

    /// Core Audio restarts during a press; for its first seconds it lists no Ghostex Microphone
    /// and shows the user's own microphone. The record of what to give back must outlive that, or
    /// nobody gives the input back once Core Audio puts Ghostex Microphone back as the default.
    #[test]
    fn the_record_waits_for_ghostex_microphone_to_come_back() {
        let devices = mac();
        devices.pick(BUILT_IN);
        let (_dir, mut route) = route(&devices);
        assert!(route.claim(1, "lease-1").switched);
        let with_mic = devices.restart();
        devices.back(without_ghostex_microphone(&with_mic, BUILT_IN));
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        let arrives = now + Duration::from_millis(3500);
        let mut at = now;
        while let Some(next) = route.tick(at) {
            if next > arrives {
                break;
            }
            at = next.max(at);
        }
        assert!(
            route.read_record().is_some(),
            "kept until Ghostex Microphone had time to come back"
        );
        // It arrives, and Core Audio makes it the default again (as it was before the restart).
        devices.back(with_mic);
        run_until_quiet(&mut route, arrives, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(BUILT_IN));
        assert!(route.read_record().is_none());
    }

    /// The wait while Ghostex Microphone is missing lasts its configured duration, not until the
    /// next check of a doubling schedule (which would stretch 8 s into 15 s).
    #[test]
    fn the_wait_while_ghostex_microphone_is_missing_lasts_what_it_says() {
        let devices = mac();
        devices.pick(BUILT_IN);
        let (_dir, mut route) = route(&devices);
        assert!(route.claim(1, "lease-1").switched);
        let with_mic = devices.restart();
        devices.back(without_ghostex_microphone(&with_mic, BUILT_IN));
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        let mut at = now;
        let mut cleared_at = None;
        while let Some(next) = route.tick(at) {
            if route.read_record().is_none() {
                cleared_at = Some(at);
                break;
            }
            if next > now + LAST_NET_PERIOD {
                break;
            }
            at = next.max(at);
        }
        if cleared_at.is_none() && route.read_record().is_none() {
            cleared_at = Some(at);
        }
        let waited = cleared_at.expect("the record went").duration_since(now);
        assert!(
            waited >= SETTLED_WHILE_MIC_MISSING
                && waited < SETTLED_WHILE_MIC_MISSING + Duration::from_secs(1),
            "waited {waited:?} for {SETTLED_WHILE_MIC_MISSING:?}"
        );
    }

    /// When Ghostex Microphone shows up while the record waits, the wait starts again from then;
    /// at its first sight Core Audio may still be about to make it the default, and a record
    /// cleared at once leaves nobody to give the input back.
    #[test]
    fn ghostex_microphone_showing_up_starts_the_wait_again() {
        let devices = mac();
        devices.pick(BUILT_IN);
        let (_dir, mut route) = route(&devices);
        assert!(route.claim(1, "lease-1").switched);
        let with_mic = devices.restart();
        devices.back(without_ghostex_microphone(&with_mic, BUILT_IN));
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        let mut at = now;
        while let Some(next) = route.tick(at) {
            if next > now + Duration::from_millis(3500) {
                at = next;
                break;
            }
            at = next.max(at);
        }
        // Ghostex Microphone is listed again; Core Audio has not made it the default yet.
        devices.back(with_mic);
        devices.pick(BUILT_IN);
        route.tick(at);
        assert!(route.read_record().is_some(), "kept at its first sight");
        // Then Core Audio makes it the default, as it was before the restart.
        devices.pick(GHOSTEX_MIC_UID);
        run_until_quiet(&mut route, at, LAST_NET_PERIOD);
        assert_eq!(
            devices.default_uid().as_deref(),
            Some(BUILT_IN),
            "given back"
        );
        assert!(route.read_record().is_none());
    }

    /// A press in the seconds before Ghostex Microphone arrives switches once it is there, instead
    /// of staying unswitched.
    #[test]
    fn a_press_before_ghostex_microphone_arrives_switches_once_it_is_there() {
        let devices = mac();
        let with_mic = devices.restart();
        devices.back(without_ghostex_microphone(&with_mic, AIRPODS));
        let (_dir, mut route) = route(&devices);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let now = Instant::now();
        let outcome = route.claim_with(1, "lease-1", Some(tx), now);
        assert_eq!(outcome.reason, Some("noDevice"));
        let next = route
            .tick(now)
            .expect("looked at again while the press holds");
        devices.back(with_mic);
        route.tick(next);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        let told: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(told["routed"], true, "the phone hears it switched");
        route.release(1, Duration::ZERO, next);
        run_until_quiet(&mut route, next, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    #[test]
    fn claim_without_ghostex_microphone_changes_nothing() {
        let devices = mac();
        devices.unplug(GHOSTEX_MIC_UID);
        let (_dir, mut route) = route(&devices);
        let outcome = route.claim(1, "lease-1");
        assert_eq!(outcome.reason, Some("noDevice"));
        assert!(!outcome.routed);
        assert!(devices.sets.lock().unwrap().is_empty());
        assert!(route.read_record().is_none());
    }

    #[test]
    fn claim_when_already_the_default_leaves_it_as_it_was() {
        let devices = mac();
        devices.pick(GHOSTEX_MIC_UID);
        let (_dir, mut route) = route(&devices);
        let outcome = route.claim(1, "lease-1");
        assert!(outcome.routed && !outcome.switched);
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        route.tick(now);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        assert!(devices.sets.lock().unwrap().is_empty());
        assert!(route.read_record().is_none());
    }

    #[test]
    fn claim_that_core_audio_refuses_leaves_nothing_to_give_back() {
        let devices = mac();
        devices
            .refuse
            .lock()
            .unwrap()
            .insert(GHOSTEX_MIC_UID.into());
        let (_dir, mut route) = route(&devices);
        let outcome = route.claim(1, "lease-1");
        assert_eq!(outcome.reason, Some("failed"));
        assert!(route.read_record().is_none());
        assert_eq!(
            route.tick(Instant::now()),
            None,
            "a clear no is not tried again"
        );
    }

    /// A record left on disk by an earlier run must not stop the next switch.
    #[test]
    fn a_stale_record_does_not_block_the_next_switch() {
        let devices = mac();
        let (dir, mut route) = route(&devices);
        route.claim(1, "v1");
        drop(route); // a crash, or a give-back that never finished
        devices.pick(BUILT_IN); // Restart sound or the user moved it while the record stayed
        let mut next_run = InputRoute::new(dir.path().join(RECORD_FILE_NAME), devices.clone());
        let outcome = next_run.claim(2, "v2");
        assert!(outcome.routed && outcome.switched, "{outcome:?}");
        assert_eq!(outcome.previous.as_deref(), Some("MacBook Pro Microphone"));
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        let now = Instant::now();
        next_run.release(2, Duration::ZERO, now);
        run_until_quiet(&mut next_run, now, LAST_NET_PERIOD);
        assert_eq!(
            devices.default_uid().as_deref(),
            Some(BUILT_IN),
            "what was there right before the last switch comes back"
        );
    }

    // release / tick rows

    #[test]
    fn coming_back_within_the_grace_does_not_switch_back_and_forth() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        let now = Instant::now();
        route.release(1, LEAVE_GRACE, now);
        route.claim(1, "lease-1");
        run_until_quiet(&mut route, now, LEAVE_GRACE * 3);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        assert_eq!(
            devices.sets.lock().unwrap().len(),
            1,
            "switched once, never back"
        );
    }

    #[test]
    fn the_last_of_two_viewers_restores() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        let second = route.claim(2, "lease-2");
        assert!(second.routed && !second.switched);
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        route.tick(now);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        route.release(2, Duration::ZERO, now);
        route.tick(now);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    /// Two viewers leave half a second apart; the second end must still wake.
    #[test]
    fn two_viewers_leaving_one_after_the_other() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "v1");
        route.claim(2, "v2");
        let t0 = Instant::now();
        route.release(1, LEAVE_GRACE, t0 + Duration::from_millis(1000));
        route.release(2, LEAVE_GRACE, t0 + Duration::from_millis(1500));
        assert_eq!(
            route.tick(t0 + Duration::from_millis(1500)),
            Some(t0 + Duration::from_millis(3000))
        );
        assert_eq!(
            route.tick(t0 + Duration::from_millis(3000)),
            Some(t0 + Duration::from_millis(3500))
        );
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        route.tick(t0 + Duration::from_millis(3500));
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    /// The same lease's dead socket closes after its new socket claimed.
    #[test]
    fn an_old_socket_does_not_end_the_new_ones_claim() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1"); // socket 1
        route.claim(2, "lease-1"); // socket 2, same lease, after a Wi-Fi drop
        let now = Instant::now();
        route.disconnect(1, now); // socket 1 finally closes
        let later = now + Duration::from_secs(20);
        run_until_quiet(&mut route, now, Duration::from_secs(20));
        assert_eq!(
            devices.default_uid().as_deref(),
            Some(GHOSTEX_MIC_UID),
            "socket 2 still talks"
        );
        route.release(2, LEAVE_GRACE, later);
        run_until_quiet(&mut route, later, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    #[test]
    fn a_release_from_a_connection_that_never_claimed_changes_nothing() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        let now = Instant::now();
        route.release(7, Duration::ZERO, now);
        route.disconnect(8, now);
        assert_eq!(route.tick(now), None);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
    }

    /// A phone that disconnects gives the input back at once; one that comes back takes it again
    /// with its next press.
    #[test]
    fn a_lost_link_gives_back_at_once() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        let now = Instant::now();
        route.disconnect(1, now);
        route.tick(now);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        let back = route.claim(2, "lease-1");
        assert!(back.switched, "{back:?}");
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
    }

    /// The last net: a claim whose connection vanished without a release ends at once.
    #[test]
    fn last_net_ends_a_claim_that_outlived_its_connection() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        route.connections.clear(); // the worker died without saying so
        let now = Instant::now();
        route.tick(now);
        route.tick(now);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    // give back rows

    /// Core Audio answers an empty list while it restarts (Restart sound, login).
    #[test]
    fn an_empty_answer_keeps_what_to_give_back() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "v1");
        let saved = devices.restart();
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        assert_eq!(
            route.tick(now),
            Some(now + FIRST_RETRY),
            "try again in a second"
        );
        assert!(route.read_record().is_some(), "the record is kept");
        assert_eq!(
            route.tick(now + FIRST_RETRY),
            Some(now + FIRST_RETRY * 3),
            "doubling"
        );
        devices.back(saved);
        route.tick(now + FIRST_RETRY * 3);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        run_until_quiet(&mut route, now + FIRST_RETRY * 3, LAST_NET_PERIOD);
        assert!(route.read_record().is_none());
    }

    #[test]
    fn an_input_picked_meanwhile_is_left_alone() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        devices.pick(BUILT_IN);
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        run_until_quiet(&mut route, now, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(BUILT_IN));
        assert!(route.read_record().is_none());
        assert_eq!(
            devices.sets.lock().unwrap().len(),
            1,
            "only the first switch"
        );
    }

    #[test]
    fn a_previous_input_that_is_gone_leaves_the_built_in_one() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        devices.unplug(AIRPODS);
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        route.tick(now);
        assert_eq!(devices.default_uid().as_deref(), Some(BUILT_IN));
    }

    /// A Mac without a built-in input, and an input that refuses, try the next available input.
    #[test]
    fn a_refusing_input_moves_on_to_the_next_one() {
        let devices = FakeDevices::with(
            &[
                (AIRPODS, "AirPods", false),
                (USB, "USB Microphone", false),
                (GHOSTEX_MIC_UID, "Ghostex Microphone", false),
            ],
            AIRPODS,
        );
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        devices.unplug(AIRPODS);
        devices.pick(GHOSTEX_MIC_UID);
        devices.refuse.lock().unwrap().insert(USB.into());
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        assert!(route.tick(now).is_some(), "nothing took it: try again");
        assert!(route.read_record().is_some());
        devices.refuse.lock().unwrap().clear();
        run_until_quiet(&mut route, now, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(USB));
    }

    /// When the driver is removed while a viewer talks, the previous input comes back.
    #[test]
    fn the_previous_input_comes_back_when_ghostex_microphone_went_away() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        devices.unplug(GHOSTEX_MIC_UID); // the computer picks the built-in input itself
        assert_eq!(devices.default_uid().as_deref(), Some(BUILT_IN));
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        route.tick(now);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        run_until_quiet(&mut route, now, LAST_NET_PERIOD);
        assert!(route.read_record().is_none());
    }

    #[test]
    fn with_both_gone_the_computers_own_pick_stays_after_an_hour() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        devices.unplug(GHOSTEX_MIC_UID);
        devices.unplug(AIRPODS);
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        assert!(route.tick(now).is_some());
        assert!(route.read_record().is_some(), "AirPods may come back");
        assert_eq!(route.tick(now + GIVE_UP_WHEN_BOTH_GONE), None);
        assert!(route.read_record().is_none());
        assert_eq!(devices.default_uid().as_deref(), Some(BUILT_IN));
    }

    /// Settling is measured: the record goes only once a check a second later agrees with the one
    /// before.
    #[test]
    fn the_record_goes_only_when_two_looks_agree() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        route.tick(now); // AirPods set back
        assert!(route.read_record().is_some());
        route.tick(now + FIRST_RETRY); // first look: AirPods
        assert!(route.read_record().is_some());
        route.tick(now + FIRST_RETRY * 3); // second look, two seconds later: AirPods
        assert!(route.read_record().is_none());
    }

    /// Core Audio starting lists the built-in input first; that must not settle a give-back that
    /// Core Audio then turns back to Ghostex Microphone.
    #[test]
    fn a_partial_list_while_core_audio_starts_does_not_settle_early() {
        let devices = FakeDevices::with(
            &[
                (BUILT_IN, "MacBook Pro Microphone", true),
                (GHOSTEX_MIC_UID, "Ghostex Microphone", false),
            ],
            BUILT_IN,
        );
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        let full = devices.restart();
        // Starting: only the built-in input so far, and it is the default.
        *devices.state.lock().unwrap() = InputSnapshot {
            default: full.inputs.iter().find(|d| d.uid == BUILT_IN).cloned(),
            inputs: full
                .inputs
                .iter()
                .filter(|d| d.uid == BUILT_IN)
                .cloned()
                .collect(),
        };
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        route.tick(now);
        assert!(route.read_record().is_some(), "not settled on one look");
        devices.back(full); // its saved default, Ghostex Microphone, comes back
        run_until_quiet(&mut route, now, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(BUILT_IN));
        assert!(route.read_record().is_none());
    }

    // start, stop

    #[test]
    fn a_crash_is_repaired_on_the_next_start() {
        let devices = mac();
        let (dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        drop(route); // gxserver dies with the claim open
        let mut after_restart = InputRoute::new(dir.path().join(RECORD_FILE_NAME), devices.clone());
        run_until_quiet(&mut after_restart, Instant::now(), LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        assert!(after_restart.read_record().is_none());
    }

    /// A Mac restart: Core Audio has no inputs for a moment after login.
    #[test]
    fn a_start_before_core_audio_is_ready_tries_until_it_is() {
        let devices = mac();
        let (dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        drop(route);
        let saved = devices.restart();
        let mut after_login = InputRoute::new(dir.path().join(RECORD_FILE_NAME), devices.clone());
        let now = Instant::now();
        assert!(after_login.tick(now).is_some());
        devices.back(saved);
        run_until_quiet(&mut after_login, now, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    #[test]
    fn stopping_gxserver_gives_back_even_with_panels_open() {
        let devices = mac();
        let (dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        route.claim(2, "lease-2");
        route.shutdown();
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        assert!(route.read_record().is_some(), "the next start confirms it");
        let mut next_start = InputRoute::new(dir.path().join(RECORD_FILE_NAME), devices.clone());
        run_until_quiet(&mut next_start, Instant::now(), LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        assert!(next_start.read_record().is_none());
    }

    #[test]
    fn a_stop_that_cannot_give_back_leaves_it_for_the_next_start() {
        let devices = mac();
        let (dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        let saved = devices.restart();
        route.shutdown();
        assert!(route.read_record().is_some());
        devices.back(saved);
        let mut next_start = InputRoute::new(dir.path().join(RECORD_FILE_NAME), devices.clone());
        next_start.tick(Instant::now());
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    #[test]
    fn with_no_record_a_tick_asks_core_audio_nothing() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        let saved = devices.restart(); // a snapshot would come back empty and be noted
        assert_eq!(route.tick(Instant::now()), None);
        assert!(route.retry_at.is_none());
        devices.back(saved);
    }

    // Unknown outcomes, loopback helper, and shutdown guards

    /// A switch whose answer was lost may still have switched; what to give back must stay.
    #[test]
    fn a_switch_that_timed_out_keeps_what_to_give_back() {
        let devices = mac();
        devices.late.lock().unwrap().insert(GHOSTEX_MIC_UID.into());
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        assert!(route.read_record().is_some(), "kept: it may have switched");
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        run_until_quiet(&mut route, now, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    /// A switch whose request never arrived is retried on the next check.
    #[test]
    fn a_switch_that_never_arrived_is_made_on_the_next_look() {
        let devices = mac();
        devices.lost.lock().unwrap().insert(GHOSTEX_MIC_UID.into());
        let (_dir, mut route) = route(&devices);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let now = Instant::now();
        let outcome = route.claim_with(1, "lease-1", Some(tx), now);
        assert_eq!(outcome.reason, Some("failed"));
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
        devices.lost.lock().unwrap().clear();
        run_until_quiet(&mut route, now, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        let told: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(told["routed"], true);
    }

    /// Giving back, a timed-out set is not a refusal and never moves on to another input.
    #[test]
    fn a_timed_out_give_back_does_not_move_on() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.claim(1, "lease-1");
        devices.lost.lock().unwrap().insert(AIRPODS.into());
        let now = Instant::now();
        route.release(1, Duration::ZERO, now);
        route.tick(now);
        assert!(
            !devices
                .sets
                .lock()
                .unwrap()
                .iter()
                .any(|uid| uid == BUILT_IN),
            "the built-in input must not replace the user's AirPods: {:?}",
            devices.sets.lock().unwrap()
        );
        devices.lost.lock().unwrap().clear();
        run_until_quiet(&mut route, now, LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    /// A press switches through the running helper (`/audio-input`) on this computer's loopback,
    /// with the helper's password; plain and chunked answers are both read.
    #[test]
    fn the_running_helper_is_asked_over_loopback() {
        for chunked in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                use std::io::{Read, Write};
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.ends_with(b"}") {
                    let n = stream.read(&mut buf).unwrap();
                    assert!(n > 0, "the request ended early");
                    request.extend_from_slice(&buf[..n]);
                }
                let body = r#"{"ok":true}"#;
                let answer = if chunked {
                    format!(
                        "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                        body.len()
                    )
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}",
                        body.len()
                    )
                };
                stream.write_all(answer.as_bytes()).unwrap();
                String::from_utf8(request).unwrap()
            });
            let (status, body) = audio_input_request(
                port,
                "secret",
                Some(&serde_json::json!({ "set": GHOSTEX_MIC_UID })),
            )
            .unwrap();
            let request = server.join().unwrap();
            assert_eq!(status, 200);
            assert_eq!(body, br#"{"ok":true}"#.to_vec());
            assert!(
                request.starts_with("POST /audio-input HTTP/1.1"),
                "{request}"
            );
            assert!(
                request.contains("Authorization: Basic OnNlY3JldA=="),
                "{request}"
            );
            assert!(request.contains(GHOSTEX_MIC_UID), "{request}");
        }
    }

    /// A helper that refuses the connection never got the request, so a switch may safely go
    /// through a new helper process instead of waiting for the next check.
    #[test]
    fn a_refused_connection_never_reached_the_helper() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let asked = audio_input_request(port, "secret", Some(&serde_json::json!({ "set": "x" })));
        assert!(matches!(asked, Err(AskError::NotReached(_))), "{asked:?}");
    }

    /// A press is an explicit user action, so it switches over an input picked at the Mac (even
    /// while another phone still talks), and restores whatever was active at that press.
    #[test]
    fn a_press_switches_over_a_pick_and_gives_back_what_was_there() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        let now = Instant::now();
        route.claim(1, "lease-1");
        devices.pick(BUILT_IN); // somebody at the Mac while the first phone talks
        let second = route.claim(2, "lease-2");
        assert!(second.switched, "{second:?}");
        assert_eq!(second.previous.as_deref(), Some("MacBook Pro Microphone"));
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
        // Both played out: what was there at the last press comes back.
        route.release(1, Duration::ZERO, now);
        route.release(2, Duration::ZERO, now);
        run_until_quiet(&mut route, now, Duration::from_secs(20));
        assert_eq!(devices.default_uid().as_deref(), Some(BUILT_IN));
    }

    /// When Core Audio cannot answer as a press begins, the switch is retried once it can.
    #[test]
    fn a_switch_core_audio_could_not_answer_is_tried_again() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        let saved = devices.restart();
        let outcome = route.claim(1, "lease-1");
        assert_eq!(outcome.reason, Some("failed"));
        devices.back(saved);
        run_until_quiet(&mut route, Instant::now(), LAST_NET_PERIOD);
        assert_eq!(devices.default_uid().as_deref(), Some(GHOSTEX_MIC_UID));
    }

    /// A claim that lands during the shutdown tail switches nothing.
    #[test]
    fn no_switch_after_stopping() {
        let devices = mac();
        let (_dir, mut route) = route(&devices);
        route.shutdown();
        route.claim(1, "lease-1");
        assert_eq!(devices.default_uid().as_deref(), Some(AIRPODS));
    }

    #[test]
    fn the_viewer_hears_what_happened() {
        let outcome = RouteOutcome {
            routed: true,
            switched: true,
            previous: Some("AirPods".into()),
            current: Some("Ghostex Microphone".into()),
            reason: None,
        };
        let message: Value = serde_json::from_str(&outcome.to_message()).unwrap();
        assert_eq!(message["t"], "micRoute");
        assert_eq!(message["previous"], "AirPods");
        assert_eq!(message["switched"], true);
    }
}
