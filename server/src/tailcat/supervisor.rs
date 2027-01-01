use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::paths::GxserverPaths;

use super::binary::*;
use super::keys::*;
use super::repository::ports_csv;
use super::types::*;

const POLL_INTERVAL: Duration = Duration::from_millis(200);
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// A child that stayed up this long counts as a healthy start, so the next
/// crash restarts fast instead of inheriting the previous crash loop's delay.
const STABLE_UPTIME: Duration = Duration::from_secs(30);
const STOP_WAIT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long an answer gets to leave through a helper before that helper starts again
/// (`TailcatRuntime::answer_before_restart`).
const ANSWER_HEAD_START: Duration = Duration::from_secs(1);

thread_local! {
    /// `Some` while this thread is inside `TailcatRuntime::answer_before_restart`, and `Some(true)`
    /// once a reconcile was asked for there.
    static RECONCILE_AFTER_ANSWER: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The Easy Connect helpers: the first address, on the public relays, which every phone paired
/// so far holds; the second, on the relay Settings picked (Ghostex's own by default); and the door
/// a device that is not on those two yet comes through (`door.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TailcatLane {
    Public,
    Relay,
    Door,
    /// The door of the user's own computers (`group.rs`), whether or not phones use Easy Connect.
    Group,
    /// The same door on Tailscale's public relays, only while the picked relay doesn't answer.
    GroupBackup,
}

impl TailcatLane {
    fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Relay => "relay",
            Self::Door => "door",
            Self::Group => "group",
            Self::GroupBackup => "groupBackup",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TailcatServeSpec {
    pub(super) lane: TailcatLane,
    pub(super) addr_file: PathBuf,
    /// Sorted. Empty admits any client, which only the door does while a pairing code is shown.
    pub(super) allowed_client_keys: Vec<String>,
    pub(super) binary_path: PathBuf,
    pub(super) key_file: PathBuf,
    pub(super) ports: Vec<u16>,
}

#[derive(Clone, Default)]
pub struct TailcatRuntime {
    pub(super) inner: Arc<Mutex<TailcatRuntimeInner>>,
    /// Held for one reconcile at a time: a knock, a closing pairing window and a settings save can
    /// ask at the same moment, and two reconciles that both find a helper out of date would each
    /// start it again.
    reconciling: Arc<Mutex<()>>,
}

#[derive(Default)]
pub(super) struct TailcatLaneState {
    pub(super) generation: u64,
    pub(super) spec: Option<TailcatServeSpec>,
    stop_tx: Option<mpsc::Sender<mpsc::SyncSender<()>>>,
    pub(super) running: bool,
    pub(super) token: Option<String>,
    last_error: Option<String>,
    /// Why gxserver is stopping this lane's helper now, for the log (`take_stop_reason`).
    stop_reason: Option<&'static str>,
    /// When this lane's helper was last started again for a silent relay (`relay_check.rs`). It
    /// outlives each helper, so the once-in-ten-minutes limit holds across restarts for other
    /// reasons.
    relay_restart: super::relay_check::RelayRestartClock,
}

#[derive(Default)]
pub(super) struct TailcatRuntimeInner {
    public: TailcatLaneState,
    relay: TailcatLaneState,
    door: TailcatLaneState,
    group: TailcatLaneState,
    group_backup: TailcatLaneState,
    binary_version: Option<(PathBuf, Option<String>)>,
    /// While set and in the future, a pairing code is shown or a device waits as Pending: the door
    /// runs open and a key turned away at a helper is let in (`door.rs`).
    pub(super) pairing_open_until: Option<Instant>,
    /// The unsaved keys each main helper let in on a knock (`door.rs`).
    pub(super) admission: super::door::Admission,
    /// The relay the running door's key is pinned to; `None` on the public relays.
    pub(super) door_relay_host: Option<String>,
    /// gxserver's folders, kept from the first reconcile so a knock can reconcile again.
    pub(super) paths: Option<GxserverPaths>,
    /// The relay the second helper is set up for (`TailcatRelaySetting::relay_host`).
    relay_host: Option<String>,
    /// The last `/generate_204` answer of the relay named first, for that relay only.
    relay_reachable: Option<(String, bool)>,
    /// Set by [`TailcatRuntime::stop`]: no helper starts again after it.
    stopped: bool,
    /// Where link records go (`link_log.rs`); none in tests.
    logger: Option<std::sync::Arc<crate::logging::GxserverLogger>>,
}

impl TailcatRuntimeInner {
    pub(super) fn lane(&mut self, lane: TailcatLane) -> &mut TailcatLaneState {
        match lane {
            TailcatLane::Public => &mut self.public,
            TailcatLane::Relay => &mut self.relay,
            TailcatLane::Door => &mut self.door,
            TailcatLane::Group => &mut self.group,
            TailcatLane::GroupBackup => &mut self.group_backup,
        }
    }
}

fn lane_snapshot(lane: &TailcatLaneState) -> TailcatLaneSnapshot {
    TailcatLaneSnapshot {
        running: lane.running,
        token: lane.token.clone(),
        last_error: lane.last_error.clone(),
    }
}

impl TailcatRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// A runtime whose helpers record each Easy Connect link in gxserver's log.
    pub fn with_logger(logger: Arc<crate::logging::GxserverLogger>) -> Self {
        let runtime = Self::default();
        if let Ok(mut inner) = runtime.inner.lock() {
            inner.logger = Some(logger);
        }
        runtime
    }

    pub(super) fn one_at_a_time(&self) -> std::sync::MutexGuard<'_, ()> {
        self.reconciling
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn snapshot(&self) -> TailcatRuntimeSnapshot {
        let Ok(inner) = self.inner.lock() else {
            return TailcatRuntimeSnapshot::default();
        };
        let relay_reachable = match (&inner.relay_host, &inner.relay_reachable) {
            (Some(host), Some((probed, reachable))) if host == probed => Some(*reachable),
            _ => None,
        };
        TailcatRuntimeSnapshot {
            running: inner.public.running,
            token: inner.public.token.clone(),
            last_error: inner.public.last_error.clone(),
            relay: lane_snapshot(&inner.relay),
            relay_host: inner.relay_host.clone(),
            relay_reachable,
        }
    }

    /// `tailcat version` is a process spawn, so it is resolved once per binary
    /// path and then answered from memory for every later status read.
    pub(crate) fn binary_version(&self, binary_path: &std::path::Path) -> Option<String> {
        if let Ok(inner) = self.inner.lock() {
            if let Some((cached_path, version)) = inner.binary_version.as_ref() {
                if cached_path == binary_path {
                    return version.clone();
                }
            }
        }
        let version = read_tailcat_binary_version(binary_path);
        if let Ok(mut inner) = self.inner.lock() {
            inner.binary_version = Some((binary_path.to_path_buf(), version.clone()));
        }
        version
    }

    /// The helper file changed in place (an Update): its version is read again.
    pub(crate) fn forget_binary_version(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.binary_version = None;
        }
    }

    /// Starts every running helper again from the saved state, on the helper file as it is now
    /// (an Update replaced it under the same path, which `apply` alone sees as no change). The
    /// keys, the allow-list, the ports and the devices let in on a knock stay as they are.
    /// SEE-ALSO: server/src/tailcat/install.rs (`update`).
    pub(crate) fn restart_helpers(&self, paths: &GxserverPaths, reason: &'static str) {
        {
            let _one_at_a_time = self.one_at_a_time();
            for lane in [TailcatLane::Group, TailcatLane::GroupBackup] {
                let group = self.inner.lock().ok();
                if let Some(spec) = group.and_then(|mut i| i.lane(lane).spec.clone()) {
                    self.stop_lane(lane, reason);
                    self.start(spec, reason);
                }
            }
        }
        let Ok(db) = crate::storage::open_gxserver_database(paths) else {
            return;
        };
        let Ok(state) = super::repository::read_tailcat_state_or_default(
            &super::repository::TailcatRepository::new(&db),
        ) else {
            return;
        };
        if !state.enabled {
            return;
        }
        {
            let _one_at_a_time = self.one_at_a_time();
            for lane in [TailcatLane::Public, TailcatLane::Relay, TailcatLane::Door] {
                let running = self
                    .inner
                    .lock()
                    .is_ok_and(|mut inner| inner.lane(lane).spec.is_some());
                if running {
                    self.stop_lane(lane, reason);
                }
            }
        }
        self.apply(paths, &state);
    }

    /*
    CDXC:RemotePairing 2026-09-01:
    One reconcile entry point for every trigger — enable/disable, a port or
    allow-list edit, and daemon start — so the sidecar's command line is always
    a pure function of persisted state. Restart only when the resolved spec
    actually differs; an unrelated settings save must not drop live tunnels.
    */
    pub(crate) fn apply(&self, paths: &GxserverPaths, state: &TailcatState) {
        // Asked for inside `answer_before_restart`: the saved state is reconciled after the answer.
        if RECONCILE_AFTER_ANSWER.with(|held| held.replace(held.get().map(|_| true)).is_some()) {
            return;
        }
        let _one_at_a_time = self.one_at_a_time();
        if let Ok(mut inner) = self.inner.lock() {
            inner.paths.get_or_insert_with(|| paths.clone());
        }
        if !state.enabled {
            if let Ok(mut inner) = self.inner.lock() {
                inner.pairing_open_until = None;
            }
            self.stop_because("turnedOff");
            self.set_last_error(TailcatLane::Public, None);
            self.set_last_error(TailcatLane::Relay, None);
            return;
        }
        let Some(binary_path) = resolve_host_tailcat_binary(paths) else {
            self.stop_because("helperMissing");
            // CDXC:Notices 2026-11-06: Settings > Devices shows these to a person (Q1410); raw errors go to the log.
            // CDXC:RemotePairing 2026-11-11 FIX: GitHub #559, the Mac app doesn't carry the helper, so "Reinstall Ghostex" could never bring it back; the pages offer Install for this state (server/src/tailcat/install.rs).
            eprintln!(
                "[gxserver] tailcat binary not found (bundled, managed or GHOSTEX_TAILCAT_BIN)"
            );
            self.set_last_error(
                TailcatLane::Public,
                Some(
                    "The Easy Connect helper isn't installed on this computer yet. Install it from Settings > Devices or Connect a Device."
                        .to_string(),
                ),
            );
            return;
        };
        let saved = super::door::saved_client_keys(&state.allowed_client_keys);
        /*
        CDXC:RemotePairing 2026-12-30 DECISION:
        User (GitHub #3459, Q3966): when Easy Connect is on with no paired devices and no pairing window open, stay in standby with no `tailcat serve` helpers running and no relay reachability probes. An empty allow-list admits nobody anyway (`--allow=none`), so holding two live relay tunnels open 24/7 only adds background traffic and retry noise during outages. Helpers wake as soon as a pairing window opens (`hold_pairing_window_open`) or a paired device key is saved, and return to standby when the window closes without a pairing or the last device is removed.
        */
        if saved.is_empty() && !self.pairing_window_open() {
            if let Ok(mut inner) = self.inner.lock() {
                inner.relay_host = state.relay.relay_host();
            }
            self.stop_because("noPairedDevices");
            self.set_last_error(TailcatLane::Public, None);
            self.set_last_error(TailcatLane::Relay, None);
            return;
        }
        let key_file = tailcat_key_file(paths);
        if let Err(error) = ensure_tailcat_key_file(&binary_path, &key_file) {
            self.stop_because("keyMissing");
            eprintln!("[gxserver] could not create the tailcat server key: {error}");
            self.set_last_error(
                TailcatLane::Public,
                Some("Easy Connect couldn't set itself up. Turn it off and on again.".to_string()),
            );
            return;
        }
        if let Err(error) = record_host_tailcat_binary(paths, &binary_path) {
            self.stop_because("helperMissing");
            self.set_last_error(
                TailcatLane::Public,
                Some(format!("Could not record the Easy Connect helper: {error}")),
            );
            return;
        }
        self.reconcile_main_lane(
            TailcatServeSpec {
                lane: TailcatLane::Public,
                addr_file: tailcat_address_file(paths),
                allowed_client_keys: Vec::new(),
                binary_path,
                key_file,
                ports: tailcat_served_ports(state),
            },
            &saved,
        );
        self.apply_relay(paths, state, &saved);
        self.apply_door(paths, state);
        super::door::remember_door_address(paths, state.relay.relay_host().as_deref());
    }

    /*
    CDXC:RemotePairing 2026-11-10 WHY:
    A paired phone registers a key of its own for this computer through the tunnel it is connected by (`/api/registerEasyConnectClientKey`), and taking that key means starting the helpers again, which ends that tunnel. Done before the answer was sent, the answer was lost every time: measured with a lab phone on the phone's own bridge, the request failed after 6 s, the phone kept its shared key, sat 6.7 s without a connection and had to ask a second time. The change is saved at once and the helpers start again a moment after the answer went out, so the phone hears "accepted", dials again on its new key, and its hello (repeated every second) is let in as soon as the helpers are back.
    SEE-ALSO: server/src/remote_access/http.rs (the endpoint), apps/mobile/app/src/machines/easyConnectLinkKey.ts.
    */
    /// Runs `work` with the reconciles it asks for on this thread held back, and runs one from the
    /// saved state `ANSWER_HEAD_START` after it returned.
    pub fn answer_before_restart<T>(&self, paths: &GxserverPaths, work: impl FnOnce() -> T) -> T {
        struct Held;
        impl Drop for Held {
            fn drop(&mut self) {
                RECONCILE_AFTER_ANSWER.with(|held| held.set(None));
            }
        }
        RECONCILE_AFTER_ANSWER.with(|held| held.set(Some(false)));
        let held = Held;
        let result = work();
        let asked = RECONCILE_AFTER_ANSWER.with(|held| held.get()) == Some(true);
        drop(held);
        if asked {
            let runtime = self.clone();
            let paths = paths.clone();
            thread::spawn(move || {
                thread::sleep(ANSWER_HEAD_START);
                super::status::start_tailcat_from_persisted_state(&paths, &runtime);
            });
        }
        result
    }

    /// Brings one of the two main helpers in line with `spec` and the saved allow-list: it serves
    /// every saved key plus the ones that knocked at it (`door.rs`), and starts again when that
    /// list or anything else on its command line changed.
    fn reconcile_main_lane(&self, mut spec: TailcatServeSpec, saved: &[String]) {
        let lane = spec.lane;
        let served = self
            .inner
            .lock()
            .map(|mut inner| inner.admission.served_list(lane, saved))
            .unwrap_or_default();
        spec.allowed_client_keys = served_allow_list(served);
        self.reconcile_lane(spec);
    }

    /// Runs the door, open, while a pairing code is shown or a device waits as Pending, and stops
    /// it otherwise (`door.rs`). No saved address list names it, so stopping it cuts nobody.
    fn apply_door(&self, paths: &GxserverPaths, state: &TailcatState) {
        if !self.pairing_window_open() {
            self.stop_lane(TailcatLane::Door, "doorNotNeeded");
            return;
        }
        let (running, relay_host) = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            let relay_ready = inner.relay.running
                && matches!(
                    (&inner.relay_host, &inner.relay_reachable),
                    (Some(host), Some((probed, true))) if host == probed
                );
            (
                inner.lane(TailcatLane::Door).spec.clone(),
                inner.relay_host.clone().filter(|_| relay_ready),
            )
        };
        // A running door keeps its key: the code on screen names that address.
        let (binary_path, key_file) = match running {
            Some(spec) => (spec.binary_path, spec.key_file),
            None => {
                let Some(helper) = super::door::door_helper(paths, relay_host.as_deref()) else {
                    return;
                };
                let pinned = (helper.1
                    == super::door::tailcat_door_key_file(paths, relay_host.as_deref()))
                .then_some(relay_host)
                .flatten();
                if let Ok(mut inner) = self.inner.lock() {
                    inner.door_relay_host = pinned;
                }
                helper
            }
        };
        self.reconcile_lane(TailcatServeSpec {
            lane: TailcatLane::Door,
            addr_file: super::door::tailcat_door_address_file(paths),
            allowed_client_keys: Vec::new(),
            binary_path,
            key_file,
            ports: tailcat_served_ports(state),
        });
    }

    /*
    CDXC:RemotePairing 2026-11-06 DECISION:
    User (Q1490 B, approved plan "How Ghostex would point at it, without re-pairing"): the relay is part of an address, so moving a computer to Ghostex's relay must not replace its key: gxserver makes a second key pinned to the relay (`genkey --region=<host>`) and runs a second `tailcat serve` beside the first, on the same ports with the same allow-list. The first key, helper and address stay exactly as they were, so a phone that never updates keeps working on the public relays. The second helper uses the newest tailcat here (v0.6.0 or later, as dialing does), since no phone holds its address yet; when there is none, or its relay is down, Easy Connect simply has the first address alone.
    SEE-ALSO: server/src/tailcat/types.rs (`TailcatRelaySetting`), server/src/remote_access/easy_connect_addresses.rs.
    */
    fn apply_relay(&self, paths: &GxserverPaths, state: &TailcatState, saved: &[String]) {
        let host = state.relay.relay_host();
        if let Ok(mut inner) = self.inner.lock() {
            inner.relay_host = host.clone();
        }
        let Some(host) = host else {
            self.stop_main_lane_for_good(TailcatLane::Relay, "relayOff");
            self.set_last_error(TailcatLane::Relay, None);
            return;
        };
        let Some(binary_path) = resolve_client_tailcat_binary() else {
            self.stop_main_lane_for_good(TailcatLane::Relay, "relayOff");
            self.set_last_error(
                TailcatLane::Relay,
                Some("Ghostex's relay needs a newer Easy Connect helper; install it above. The public relays still work.".to_string()),
            );
            return;
        };
        let key_file = tailcat_relay_key_file(paths, &host);
        if let Err(error) = ensure_tailcat_relay_key_file(&binary_path, &key_file, &host) {
            self.stop_main_lane_for_good(TailcatLane::Relay, "relayOff");
            eprintln!("[gxserver] could not create the tailcat relay key for {host}: {error}");
            self.set_last_error(
                TailcatLane::Relay,
                Some(
                    "Easy Connect couldn't set up the relay address. The public relays still work."
                        .to_string(),
                ),
            );
            return;
        }
        self.reconcile_main_lane(
            TailcatServeSpec {
                lane: TailcatLane::Relay,
                addr_file: tailcat_relay_address_file(paths),
                allowed_client_keys: Vec::new(),
                binary_path,
                key_file,
                ports: tailcat_served_ports(state),
            },
            saved,
        );
    }

    /// Stops a main helper that is not coming back with this state, and forgets what `door.rs`
    /// kept for it.
    fn stop_main_lane_for_good(&self, lane: TailcatLane, reason: &'static str) {
        self.stop_lane(lane, reason);
        if let Ok(mut inner) = self.inner.lock() {
            inner.admission.forget_lane(lane);
        }
    }

    pub(super) fn reconcile_lane(&self, spec: TailcatServeSpec) {
        if self.is_current_spec(&spec) {
            return;
        }
        let previous = self
            .inner
            .lock()
            .ok()
            .and_then(|mut inner| inner.lane(spec.lane).spec.clone());
        let reason = restart_reason(previous.as_ref(), &spec);
        self.stop_lane(spec.lane, reason);
        self.start(spec, reason);
    }

    /*
    CDXC:RemotePairing 2026-11-08 DECISION:
    User (GitHub #495 security decision): an empty Easy Connect allow-list means closed, no longer "open to anyone with the code". This replaces the 2026-10-25 "Only paired devices can connect" on/off switch below: the allow-list is always in force (`served_allow_list`), every paired phone's key goes on it when its pairing is approved, a computer that connects with Easy Connect needs its key added under Advanced, and the only time an unlisted key gets through is the pairing window (the Show QR sheet open, or a phone waiting as Pending), which the paragraph below describes and which now opens even when the list is empty.

    CDXC:RemotePairing 2026-10-25 DECISION (superseded on/off part, see above):
    User (security audit, Q4 "per-device tokens and a tunnel allow-list"): with "Only paired devices can connect" on, Easy Connect admits only the client keys on the allow-list, so a removed phone can no longer even reach this computer. A new phone has no listed key yet and must reach `/api/pairDevice` through the tunnel, so while the Show QR dialog is open the desktop asks to hold pairing open; the window closes 60 seconds after the last ask, by which time the new phone's key is on the list. Since 2026-11-10 the window no longer lifts the list of the helpers paired devices are on (that restarted them and dropped every tunnel, twice per code shown): the new device comes in through the door, a helper of its own, or by knocking (CDXC:RemotePairing 2026-11-10 in door.rs).
    SEE-ALSO: server/src/remote_access/http.rs (`/api/remotePairingCode` `openTunnel`), apps/desktop/src/app/window/settings_modal/tabs/remote/paired_devices.rs (the switch), door.rs.
    */
    pub(crate) fn hold_pairing_window_open(
        &self,
        paths: &GxserverPaths,
        state: &TailcatState,
        hold: Duration,
    ) {
        if !state.enabled {
            return;
        }
        let was_open = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            let now = Instant::now();
            let was_open = inner.pairing_open_until.is_some_and(|until| until > now);
            inner.pairing_open_until = Some(now + hold);
            was_open
        };
        if was_open {
            return;
        }
        // Starts the door open; the helpers paired devices are on keep running as they are.
        self.apply(paths, state);
        let runtime = self.clone();
        let paths = paths.clone();
        thread::spawn(move || runtime.close_pairing_window_when_due(&paths));
    }

    /// Keeps a pairing window that is open for `hold` longer, and says whether one was open: the
    /// Connect a phone window asks every second, and all but its first ask end here.
    pub(crate) fn extend_open_pairing_window(&self, hold: Duration) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        let now = Instant::now();
        let open = inner.pairing_open_until.is_some_and(|until| until > now);
        if open {
            inner.pairing_open_until = Some(now + hold);
        }
        open
    }

    fn pairing_window_open(&self) -> bool {
        self.inner.lock().ok().is_some_and(|inner| {
            inner
                .pairing_open_until
                .is_some_and(|until| until > Instant::now())
        })
    }

    /// Sleeps until the pairing window's latest deadline, then closes the door (or leaves it to the
    /// devices no main helper serves yet) and drops the keys that knocked without pairing.
    fn close_pairing_window_when_due(&self, paths: &GxserverPaths) {
        loop {
            let until = {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };
                let Some(until) = inner.pairing_open_until else {
                    return;
                };
                if until <= Instant::now() {
                    inner.pairing_open_until = None;
                    inner.admission.forget_knocks();
                    None
                } else {
                    Some(until)
                }
            };
            match until {
                Some(until) => thread::sleep(until.saturating_duration_since(Instant::now())),
                None => break,
            }
        }
        super::status::start_tailcat_from_persisted_state(paths, self);
    }

    /// Stops every helper for good (gxserver is stopping).
    ///
    /// CDXC:RemotePairing 2026-11-21 FIX: a reconcile already on its way (the one
    /// `answer_before_restart` runs a second after an answer, a knock's) could start a helper after
    /// this, and that helper, in a process group of its own, outlived gxserver: the SSH pairing tests
    /// left orphaned `tailcat serve` processes this way even after they stopped their runtime. Once
    /// stopped, `start` starts nothing.
    pub fn stop(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.stopped = true;
        }
        self.stop_lane(TailcatLane::Group, "gxserverStopping");
        self.stop_lane(TailcatLane::GroupBackup, "gxserverStopping");
        self.stop_because("gxserverStopping");
    }

    fn stop_because(&self, reason: &'static str) {
        let mut replies = Vec::new();
        for lane in [TailcatLane::Public, TailcatLane::Relay, TailcatLane::Door] {
            if let Some(reply_rx) = self.begin_stop_lane(lane, reason) {
                replies.push(reply_rx);
            }
        }
        let deadline = Instant::now() + STOP_WAIT_TIMEOUT;
        for reply_rx in replies {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let _ = reply_rx.recv_timeout(remaining);
        }
        if let Ok(mut inner) = self.inner.lock() {
            inner.admission = Default::default();
            inner.relay_reachable = None;
        }
    }

    /// Whether Easy Connect is intentionally idle in unpaired standby (enabled with a helper
    /// installed and no paired devices, so no `tailcat serve` helper is expected to be running).
    pub(crate) fn is_in_standby(&self, paths: &GxserverPaths, state: &TailcatState) -> bool {
        let snapshot = self.snapshot();
        state.enabled
            && !snapshot.running
            && snapshot.last_error.is_none()
            && super::door::saved_client_keys(&state.allowed_client_keys).is_empty()
            && resolve_host_tailcat_binary(paths).is_some()
    }

    fn begin_stop_lane(
        &self,
        lane: TailcatLane,
        reason: &'static str,
    ) -> Option<mpsc::Receiver<()>> {
        let stop_tx = {
            let Ok(mut inner) = self.inner.lock() else {
                return None;
            };
            let state = inner.lane(lane);
            state.stop_reason = Some(reason);
            state.generation = state.generation.wrapping_add(1);
            state.spec = None;
            state.running = false;
            state.token = None;
            state.stop_tx.take()
        }?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        stop_tx.send(reply_tx).ok().map(|()| reply_rx)
    }

    pub(super) fn stop_lane(&self, lane: TailcatLane, reason: &'static str) {
        if let Some(reply_rx) = self.begin_stop_lane(lane, reason) {
            let _ = reply_rx.recv_timeout(STOP_WAIT_TIMEOUT);
        }
    }

    /// Why this lane's helper was just stopped, once.
    fn take_stop_reason(&self, lane: TailcatLane) -> &'static str {
        self.inner
            .lock()
            .ok()
            .and_then(|mut inner| inner.lane(lane).stop_reason.take())
            .unwrap_or("stopped")
    }

    fn start(&self, spec: TailcatServeSpec, reason: &'static str) {
        let (stop_tx, stop_rx) = mpsc::channel();
        // The devices this helper carries, so its end can be logged for each of them.
        let peers = super::link_log::LinkPeers::default();
        let (generation, logger) = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            if inner.stopped {
                return;
            }
            let logger = inner.logger.clone();
            let state = inner.lane(spec.lane);
            state.generation = state.generation.wrapping_add(1);
            state.spec = Some(spec.clone());
            state.stop_tx = Some(stop_tx);
            state.running = false;
            state.token = None;
            state.last_error = None;
            (state.generation, logger)
        };
        if spec.lane == TailcatLane::Relay {
            let runtime = self.clone();
            let key_file = spec.key_file.clone();
            thread::spawn(move || watch_relay_reachability(runtime, generation, key_file));
        }
        let runtime = self.clone();
        thread::spawn(move || supervise(runtime, generation, spec, stop_rx, logger, reason, peers));
    }

    fn is_current_spec(&self, spec: &TailcatServeSpec) -> bool {
        self.inner
            .lock()
            .ok()
            .is_some_and(|mut inner| inner.lane(spec.lane).spec.as_ref() == Some(spec))
    }

    fn is_current_generation(&self, lane: TailcatLane, generation: u64) -> bool {
        self.inner
            .lock()
            .ok()
            .is_some_and(|mut inner| inner.lane(lane).generation == generation)
    }

    fn set_last_error(&self, lane: TailcatLane, error: Option<String>) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.lane(lane).last_error = error;
        }
    }

    fn set_relay_reachable(&self, generation: u64, host: String, reachable: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            if inner.relay.generation != generation {
                return;
            }
            inner.relay_reachable = Some((host, reachable));
        }
    }

    fn mark_running(&self, lane: TailcatLane, generation: u64, running: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            let state = inner.lane(lane);
            if state.generation != generation {
                return;
            }
            state.running = running;
            if !running {
                state.token = None;
            }
        }
    }

    fn record_error(&self, lane: TailcatLane, generation: u64, error: String) {
        if let Ok(mut inner) = self.inner.lock() {
            let state = inner.lane(lane);
            if state.generation != generation {
                return;
            }
            state.running = false;
            state.token = None;
            state.last_error = Some(error);
        }
    }

    /// The clock of `lane`'s relay check restarts, shared by every helper the lane has.
    fn relay_restart_clock(&self, lane: TailcatLane) -> super::relay_check::RelayRestartClock {
        self.inner
            .lock()
            .map(|mut inner| inner.lane(lane).relay_restart.clone())
            .unwrap_or_default()
    }

    /// The address the helper of `lane` published, while `generation` is still the current one.
    fn lane_token(&self, lane: TailcatLane, generation: u64) -> Option<String> {
        let mut inner = self.inner.lock().ok()?;
        let state = inner.lane(lane);
        (state.generation == generation)
            .then(|| state.token.clone())
            .flatten()
    }

    fn needs_token(&self, lane: TailcatLane, generation: u64) -> bool {
        self.inner.lock().ok().is_some_and(|mut inner| {
            let state = inner.lane(lane);
            state.generation == generation && state.token.is_none()
        })
    }

    fn set_token(&self, lane: TailcatLane, generation: u64, token: String) {
        let mut served_by = None;
        if let Ok(mut inner) = self.inner.lock() {
            let paths = inner.paths.clone();
            let state = inner.lane(lane);
            if state.generation != generation {
                return;
            }
            if lane == TailcatLane::Public {
                served_by = paths.zip(state.spec.as_ref().map(|spec| spec.binary_path.clone()));
            }
            // The door's address is kept for the address lists paired devices get (`door.rs`).
            if lane == TailcatLane::Door {
                if let Some(spec) = state.spec.as_ref() {
                    super::door::save_door_address(&spec.key_file, &token);
                }
            }
            state.token = Some(token.clone());
            state.last_error = None;
        }
        // Outside the lock: whether Ghostex's own helper kept the address (`helper_notice.rs`).
        if let Some((paths, binary_path)) = served_by {
            super::helper_notice::note_served_address(&paths, &binary_path, &token);
        }
    }
}

/// How often a running relay helper's relay is checked (`relay_probe.rs`).
const RELAY_PROBE_INTERVAL: Duration = Duration::from_secs(60);

/*
CDXC:RemotePairing 2026-12-30 DECISION:
User (GitHub #3459, Q3966): skip the 60-second relay reachability probe while `network_status` already knows this computer is offline, so Easy Connect does not issue useless failing HTTPS requests during outages. As soon as `network_status` reports back online, wake within a second and probe right away instead of waiting out the rest of the 60-second sleep.
*/
fn should_probe_relay_now() -> bool {
    !crate::network_status::is_offline()
}

/// Checks the second helper's relay while that helper's generation is current.
fn watch_relay_reachability(runtime: TailcatRuntime, generation: u64, key_file: PathBuf) {
    let Some(node) = super::relay_probe::read_key_relay_node(&key_file) else {
        return;
    };
    let mut last: Option<bool> = None;
    while runtime.is_current_generation(TailcatLane::Relay, generation) {
        let skipped_while_offline = !should_probe_relay_now();
        if !skipped_while_offline {
            let reachable = super::relay_probe::probe_relay(&node);
            if last != Some(reachable) {
                eprintln!(
                    "[gxserver] Easy Connect relay {} is {}",
                    node.host,
                    if reachable {
                        "reachable"
                    } else {
                        "not reachable"
                    }
                );
                last = Some(reachable);
            }
            runtime.set_relay_reachable(generation, node.host.clone(), reachable);
        }
        let deadline = Instant::now() + RELAY_PROBE_INTERVAL;
        while Instant::now() < deadline {
            if !runtime.is_current_generation(TailcatLane::Relay, generation) {
                return;
            }
            if skipped_while_offline && should_probe_relay_now() {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }
    }
}

fn supervise(
    runtime: TailcatRuntime,
    generation: u64,
    spec: TailcatServeSpec,
    stop_rx: mpsc::Receiver<mpsc::SyncSender<()>>,
    logger: Option<std::sync::Arc<crate::logging::GxserverLogger>>,
    first_reason: &'static str,
    peers: super::link_log::LinkPeers,
) {
    let lane = spec.lane;
    let mut start_reason = first_reason;
    let link_context = super::link_log::LinkLogContext {
        lane: lane.as_str(),
        relay: super::relay_probe::key_relay_label(&spec.key_file),
        logger,
    };
    // Looks whether the relay still delivers to this helper when a device it carried goes quiet,
    // and asks for the helper to be started again when it does not (`relay_check.rs`). The door
    // lives for a minute and is not checked.
    let relay_check = (lane != TailcatLane::Door).then(|| {
        let runtime = runtime.clone();
        let last_restart = runtime.relay_restart_clock(lane);
        super::relay_check::RelayCheck::new(
            // Beside the door's own helper, so with a key of its own.
            spec.key_file.with_file_name(match lane {
                TailcatLane::GroupBackup => "relay-check-backup.private.json",
                _ => "relay-check.private.json",
            }),
            Box::new(move || runtime.lane_token(lane, generation)),
            last_restart,
            link_context.clone(),
        )
    });
    let mut backoff = INITIAL_BACKOFF;
    'helper: loop {
        // The blob file is written by the child on startup; a stale one from
        // the previous run must never be reported as this run's token.
        let _ = fs::remove_file(&spec.addr_file);
        let mut child = match spawn_tailcat_serve(&spec) {
            Ok(child) => child,
            Err(error) => {
                eprintln!(
                    "[gxserver] could not start tailcat serve ({}): {error}",
                    lane.as_str()
                );
                runtime.record_error(
                    lane,
                    generation,
                    "Easy Connect didn't start. Ghostex keeps trying; turn it off and on again if this stays.".to_string(),
                );
                if wait_for_stop(&stop_rx, backoff) {
                    return;
                }
                backoff = next_backoff(backoff);
                continue;
            }
        };
        if let Some(stderr) = child.stderr.take() {
            let context = link_context.clone();
            let peers = peers.clone();
            let runtime = runtime.clone();
            let relay_check = relay_check.clone();
            thread::spawn(move || {
                super::link_log::follow_tailcat_log(stderr, context, peers, relay_check, |key| {
                    runtime.note_refused(lane, generation, key)
                })
            });
        }
        super::link_log::record_helper_event(&link_context, "started", start_reason, None);
        runtime.mark_running(lane, generation, true);
        let started_at = Instant::now();
        let mut sleep = ghostex_paths::sleep_watch::SleepWatch::default();
        let exit_reason = loop {
            if sleep.slept() {
                if let Some(check) = &relay_check {
                    check.computer_woke();
                }
            }
            if let Ok(reply) = stop_rx.try_recv() {
                terminate_process_group(&mut child);
                let reason = runtime.take_stop_reason(lane);
                let uptime_ms = started_at.elapsed().as_millis() as u64;
                super::link_log::record_helper_event(
                    &link_context,
                    "stopped",
                    reason,
                    Some(uptime_ms),
                );
                super::link_log::record_links_ended(&link_context, &peers, reason);
                let _ = reply.send(());
                return;
            }
            if relay_check
                .as_ref()
                .is_some_and(|check| check.take_restart_request())
            {
                // The relay no longer delivers to this helper and it has not noticed: a new one
                // connects to the relay anew. Same key, so the same address.
                terminate_process_group(&mut child);
                super::link_log::record_helper_event(
                    &link_context,
                    "stopped",
                    "relayConnectionSilent",
                    Some(started_at.elapsed().as_millis() as u64),
                );
                super::link_log::record_links_ended(&link_context, &peers, "relayConnectionSilent");
                // A stop that arrived meanwhile (a removed device, a changed allow-list) wins: the
                // helper is not started again on the list it had.
                if wait_for_stop(&stop_rx, Duration::ZERO) {
                    return;
                }
                start_reason = "relayConnectionSilent";
                continue 'helper;
            }
            if runtime.needs_token(lane, generation) {
                if let Some(token) = read_address_blob(&spec.addr_file) {
                    runtime.set_token(lane, generation, token);
                }
            }
            match child.try_wait() {
                Ok(Some(status)) => break format!("tailcat serve exited with {status}."),
                Ok(None) => match stop_rx.recv_timeout(POLL_INTERVAL) {
                    Ok(reply) => {
                        terminate_process_group(&mut child);
                        let reason = runtime.take_stop_reason(lane);
                        let uptime_ms = started_at.elapsed().as_millis() as u64;
                        super::link_log::record_helper_event(
                            &link_context,
                            "stopped",
                            reason,
                            Some(uptime_ms),
                        );
                        super::link_log::record_links_ended(&link_context, &peers, reason);
                        let _ = reply.send(());
                        return;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        terminate_process_group(&mut child);
                        return;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                },
                Err(error) => {
                    terminate_process_group(&mut child);
                    break format!("Could not inspect the tailcat process: {error}");
                }
            }
        };
        let was_stable = started_at.elapsed() >= STABLE_UPTIME;
        super::link_log::record_helper_event(
            &link_context,
            "exited",
            "helperExited",
            Some(started_at.elapsed().as_millis() as u64),
        );
        super::link_log::record_links_ended(&link_context, &peers, "helperExited");
        start_reason = "restartedAfterExit";
        runtime.record_error(lane, generation, exit_reason);
        if was_stable {
            backoff = INITIAL_BACKOFF;
        }
        if wait_for_stop(&stop_rx, backoff) {
            return;
        }
        backoff = next_backoff(backoff);
    }
}

fn next_backoff(current: Duration) -> Duration {
    (current * 2).min(MAX_BACKOFF)
}

/// Returns true when the supervisor was asked to stop while waiting.
fn wait_for_stop(stop_rx: &mpsc::Receiver<mpsc::SyncSender<()>>, wait: Duration) -> bool {
    match stop_rx.recv_timeout(wait) {
        Ok(reply) => {
            let _ = reply.send(());
            true
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => true,
        Err(mpsc::RecvTimeoutError::Timeout) => false,
    }
}

fn read_address_blob(addr_file: &std::path::Path) -> Option<String> {
    let text = fs::read_to_string(addr_file).ok()?;
    let token = text.trim().to_string();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

/// tailcat's `--allow` entry that admits no client (`tailcat serve --allow=none`).
pub(crate) const TAILCAT_ALLOW_NONE: &str = "none";

/// The `--allow` list a main helper is started with: the given keys, and an empty list is closed
/// (`none`), never open (CDXC:RemotePairing 2026-11-08 above). Only the door runs with no list, while
/// a pairing code is shown (`door.rs`).
/*
CDXC:RemotePairing 2026-11-09 WHY:
GitHub #520: one peer's Easy Connect link started again every 18 to 128 s while both helpers and
the relay read healthy, and nothing in the log said a link had ended or why. A link ends with the
helper that carries it (tailcat keeps its peers for the life of the process and prints nothing when
one goes quiet), and gxserver restarts a helper whenever what it serves changes: a removed
device, a key a paired device registered, a new device knocking while a pairing code is shown, the
ports, the helper binary or the relay (until 2026-11-10 also the pairing window itself, which lifted
and restored the list of both helpers; that is the door's job now, `door.rs`). Each start, stop and exit of a helper is now logged as `easyConnect.helper` with that
reason, and the end of every link it carried as `easyConnect.link` `phase: ended` with the same
reason, so a pairing that keeps failing and retrying shows as what it is.
*/
/// Why a lane's helper starts again with `next` after `previous` (none: it wasn't running).
fn restart_reason(previous: Option<&TailcatServeSpec>, next: &TailcatServeSpec) -> &'static str {
    let Some(previous) = previous else {
        return match next.lane {
            TailcatLane::Door => "pairingCodeShown",
            _ => "turnedOn",
        };
    };
    if previous.allowed_client_keys != next.allowed_client_keys {
        "allowListChanged"
    } else if previous.ports != next.ports {
        "portsChanged"
    } else if previous.binary_path != next.binary_path {
        "helperChanged"
    } else if previous.key_file != next.key_file {
        "relayChanged"
    } else {
        "settingsChanged"
    }
}

pub(crate) fn served_allow_list(mut keys: Vec<String>) -> Vec<String> {
    keys.retain(|key| !key.trim().is_empty());
    keys.sort();
    keys.dedup();
    if keys.is_empty() {
        vec![TAILCAT_ALLOW_NONE.to_string()]
    } else {
        keys
    }
}

fn spawn_tailcat_serve(spec: &TailcatServeSpec) -> std::io::Result<Child> {
    let mut command = Command::new(&spec.binary_path);
    command
        // Only the verbose log says when a link starts and when it goes direct (`link_log.rs`).
        .arg("--verbose")
        .arg("serve")
        // Emit a self-contained address blob with the DERP relay details
        // embedded. Without it the blob only references a DERP map region id,
        // so every phone has to fetch https://tailcat.dev/derpmap.json before
        // it can move a single tunnel byte — a hard-timeout network dependency
        // that fails on cellular links and filtered DNS.
        .arg("--full-address")
        .arg(format!("--key={}", spec.key_file.display()));
    if !spec.allowed_client_keys.is_empty() {
        command.arg(format!("--allow={}", spec.allowed_client_keys.join(",")));
    }
    command
        .arg(ports_csv(&spec.ports))
        .env("TAILCAT_ADDR_FILE", &spec.addr_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // UDP GSO off on Linux: a direct path through Tailscale's 1280-byte MTU crawled at 13 KB/s
    // with it on (CDXC:RemotePairing 2026-11-14 in packages/paths/src/tailcat_forward.rs).
    ghostex_paths::tailcat_forward::apply_tailcat_link_environment(&mut command);
    configure_process_group(&mut command);
    let child = command.spawn()?;
    // CDXC:RemotePairing 2026-11-10 WHY: Windows does not end a child with its parent, so a gxserver that crashed or was ended from Task Manager left its `tailcat serve` helpers running: an address stayed served by a helper nobody supervises (an open pairing door among them, review of 4ac828ff7), and the next gxserver's helper with the same key shared the relay with it. The helper joins the job that ends with gxserver; a no-op on macOS and Linux, where the helper ends at its next log line once gxserver's end of its pipe is gone.
    crate::platform::process::end_with_server(child.id());
    Ok(child)
}

pub(super) fn configure_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    #[cfg(windows)]
    {
        use crate::platform::process::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
}

pub(super) fn terminate_process_group(child: &mut Child) {
    #[cfg(unix)]
    {
        let process_group_id = child.id() as libc::pid_t;
        if process_group_id > 0 {
            unsafe {
                libc::kill(-process_group_id, libc::SIGKILL);
            }
        }
    }

    #[cfg(windows)]
    {
        let _ = crate::platform::process::background_command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{initialize_gxserver_storage, open_gxserver_database};
    use crate::tailcat::status::{apply_tailcat_state_update, read_tailcat_status_payload};

    struct RuntimeGuard(TailcatRuntime);
    impl Drop for RuntimeGuard {
        fn drop(&mut self) {
            self.0.stop();
        }
    }

    fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if check() {
                return true;
            }
            thread::sleep(Duration::from_millis(25));
        }
        check()
    }

    #[test]
    fn relay_reachability_probe_skips_while_offline() {
        assert!(should_probe_relay_now());
        {
            let _offline = crate::network_status::simulate_offline(1);
            assert!(!should_probe_relay_now());
        }
        assert!(should_probe_relay_now());
    }

    #[cfg(unix)]
    #[test]
    fn unpaired_easy_connect_stays_in_standby_and_wakes_for_pairing_and_paired_devices() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage");
        let db = open_gxserver_database(&paths).expect("database");
        let guard = RuntimeGuard(TailcatRuntime::new());
        let runtime = &guard.0;

        // Turning Easy Connect on with zero paired devices stays in standby: no helpers start.
        let record = apply_tailcat_state_update(
            &paths,
            &db,
            runtime,
            TailcatStateUpdate::SetEnabled { enabled: true },
        )
        .expect("enable");
        let status = read_tailcat_status_payload(&paths, &db, runtime);
        assert!(status.enabled);
        assert!(!status.running);
        assert!(!status.relay.running);
        assert_eq!(
            status.relay.host.as_deref(),
            Some(GHOSTEX_EASY_CONNECT_RELAY_HOST)
        );
        assert_eq!(status.last_error, None);

        assert!(runtime.is_in_standby(&paths, &record.state));

        // Opening the pairing window wakes Public, Relay, and Door from standby.
        runtime.hold_pairing_window_open(&paths, &record.state, Duration::from_millis(1500));
        assert!(
            wait_until(Duration::from_secs(5), || {
                let snap = runtime.snapshot();
                let door_running = runtime
                    .inner
                    .lock()
                    .ok()
                    .is_some_and(|mut inner| inner.lane(TailcatLane::Door).running);
                snap.running && snap.relay.running && door_running
            }),
            "pairing window should wake Public, Relay, and Door helpers"
        );

        // When the pairing window closes with no paired devices, all helpers return to standby.
        assert!(
            wait_until(Duration::from_secs(5), || {
                let snap = runtime.snapshot();
                let door_running = runtime
                    .inner
                    .lock()
                    .ok()
                    .is_some_and(|mut inner| inner.lane(TailcatLane::Door).running);
                !snap.running && !snap.relay.running && !door_running
            }),
            "helpers should stop and return to standby after an unpaired window closes"
        );

        // Adding a paired device key starts Public and Relay without needing a pairing window.
        let key = format!("nodekey:{}", "a".repeat(64));
        apply_tailcat_state_update(
            &paths,
            &db,
            runtime,
            TailcatStateUpdate::SetAllowedClientKeys {
                allowed_client_keys: vec![key],
            },
        )
        .expect("add device key");
        assert!(
            wait_until(Duration::from_secs(5), || {
                let snap = runtime.snapshot();
                snap.running && snap.relay.running
            }),
            "adding a paired device should start Public and Relay helpers"
        );

        // Removing the last paired device returns Easy Connect to standby and clears stale relay reachability.
        if let Ok(mut inner) = runtime.inner.lock() {
            inner.relay_reachable = Some((GHOSTEX_EASY_CONNECT_RELAY_HOST.to_string(), false));
        }
        apply_tailcat_state_update(
            &paths,
            &db,
            runtime,
            TailcatStateUpdate::SetAllowedClientKeys {
                allowed_client_keys: Vec::new(),
            },
        )
        .expect("remove last device key");
        assert!(
            wait_until(Duration::from_secs(5), || {
                let snap = runtime.snapshot();
                !snap.running && !snap.relay.running
            }),
            "removing the last paired device should return Easy Connect to standby"
        );
        assert_eq!(runtime.snapshot().relay_reachable, None);
    }

    #[test]
    fn wait_for_public_address_does_not_block_on_missing_relay_token() {
        let runtime = TailcatRuntime::new();
        let dummy_spec = |lane| TailcatServeSpec {
            lane,
            addr_file: PathBuf::from("/tmp/unused"),
            allowed_client_keys: Vec::new(),
            binary_path: PathBuf::from("/tmp/unused"),
            key_file: PathBuf::from("/tmp/unused"),
            ports: vec![22],
        };
        {
            let mut inner = runtime.inner.lock().unwrap();
            inner.public.spec = Some(dummy_spec(TailcatLane::Public));
            inner.public.token = Some("tcPUBLIC".to_string());
            inner.relay.spec = Some(dummy_spec(TailcatLane::Relay));
            inner.relay.token = None;
        }
        let started = Instant::now();
        runtime.wait_for_public_address(Duration::from_secs(2));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "wait_for_public_address should return immediately when Public has a token"
        );
    }
}
