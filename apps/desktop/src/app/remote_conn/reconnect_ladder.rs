//! Connecting the saved remote machines at start-up and after Settings enable one, and retrying a
//! dropped machine: at once, after 1 s and 3 s, and then as soon as it answers a knock
//! (`reconnect_schedule.rs`).
//!
//! CDXC:RemoteMachines 2026-07-21:
//! Rust-owned SSH tunnels are process-local and therefore never survive an app restart. Reconnect
//! every saved machine at start-up so cached last-seen rows become live again and the machine tab
//! receives the normal connecting/connected status sequence. Start-up attempts enter the same
//! reconnect ladder used after sleep/wake, so retryable failures back off without exhausting a
//! launch-only budget.
//!
//! CDXC:RemoteMachines 2026-09-25 WHY:
//! This ran in the QuickJS app runtime (`remote-machines.ts`), which posted `reconnectRemoteMachine`
//! back to Rust for every attempt. It moved here with the runtime port; the bookkeeping sits at the
//! top of `handle_gpui_reconnect_remote_machine_message`, the one door every connect goes through
//! (the machine tab's icon, the install dialog, a remote Recent Project's restore, and the ladder
//! itself), so a manual connect resets the ladder and an automatic one never doubles an attempt that
//! is still in flight.
//!
//! SEE-ALSO: apps/desktop/src/app/remote_conn/reconnect.rs,
//! apps/desktop/src/app/os_integration/toast_and_status_dispatch.rs (the status funnel).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use futures::future::Either;

use super::reconnect_schedule::{
    QUICK_TRIES_FOR, RetryCause, wait_before_next_knock, wait_before_next_try,
};
use crate::GhostexGpuiApp;
use crate::app::helpers::remote::knock::*;
use crate::app::helpers::{
    gpui_remote_machine_config_from_settings, gpui_remote_machine_id_from_value,
};
use crate::shared_settings;

/// How long a try must have run already to be started again when the network changes.
const STUCK_AFTER_A_CHANGE: Duration = Duration::from_millis(1500);

/// How far apart such starts are at least, so that a network that comes and goes lets one finish.
const STARTED_AGAIN_AT_MOST_EVERY: Duration = Duration::from_secs(10);

/// The pause after a knock on a machine whose silent link is still there; one that nobody answers
/// took a second itself.
const PAUSE_BETWEEN_KNOCKS: Duration = Duration::from_millis(250);

/// Whether a retry state means this computer could not even try (`reconnect_schedule.rs`).
fn retry_cause(state: &str) -> RetryCause {
    match state {
        "keychainFailed" | "tokenUnavailable" => RetryCause::LocalFault,
        _ => RetryCause::ComputerGone,
    }
}

/// States after which the machine is retried.
fn is_retry_state(state: &str) -> bool {
    matches!(
        state,
        "disconnected"
            | "failed"
            | "keychainFailed"
            | "presentationStreamFailed"
            | "presentationSubscribeFailed"
            | "sshFailed"
            | "tokenUnavailable"
            | "tunnelFailed"
    )
}

/// States of an attempt that is still running.
fn is_progress_state(state: &str) -> bool {
    matches!(
        state,
        "connecting" | "downloadingRemoteServerPackage" | "installing"
    )
}

/// States that need the user (approve an install, fix the machine's settings), so no retry.
///
/// CDXC:RemoteMachines 2026-10-02 WHY:
/// `authFailed` is a refused SSH login. Retrying it every minute sent the wrong password over and over, which Windows counts toward locking the account, and it cannot succeed until the user changes the credentials. A manual Reconnect, or saving a new SSH password, connects again.
pub(super) fn is_stop_state(state: &str) -> bool {
    matches!(
        state,
        "authFailed"
            | "pairingRequired"
            | "installApprovalRequired"
            | "installFailed"
            | "invalid"
            | "unsupported"
            | "unsupportedRemotePlatform"
    )
}

/// The ladder's memory for this app run.
#[derive(Default)]
pub(crate) struct RemoteReconnectLadder {
    started: bool,
    /// The enabled machines the last settings pass saw, so a newly enabled one is connected once.
    enabled: HashSet<String>,
    attempts: HashMap<String, usize>,
    in_flight: HashSet<String>,
    /// The generation of each armed retry timer; a timer that finds another generation was
    /// cancelled.
    timers: HashMap<String, u64>,
    timer_generation: u64,
    /// When each machine that is being retried was lost: its first failure since it last
    /// connected.
    lost_at: HashMap<String, Instant>,
    /// When the attempt that is running for a machine started.
    attempt_started: HashMap<String, Instant>,
    /// The machines whose running attempt the user started, or that installs or updates something
    /// there. Those are left alone when the network changes, as before.
    runs_to_its_end: HashSet<String>,
    /// When a machine's attempt was last started again because the network changed.
    started_again: HashMap<String, Instant>,
    /// The machines whose running attempt opens a link beside the one they have (beside.rs), with
    /// that attempt's number.
    beside: HashMap<String, u64>,
    beside_count: u64,
    /// Until when no link is opened beside a machine's own one for its silence alone.
    beside_rests: HashMap<String, Instant>,
    /// The machines that answered a knock since they were lost. One that still isn't connected
    /// didn't take the sign-in that followed.
    knocked_in_vain: HashSet<String>,
    /// Where machines answered a knock while they were connected.
    answering_doors: HashMap<String, (String, u16)>,
    /// The machines that are knocked on before a link is opened beside their silent one.
    knocking_beside: HashSet<String>,
}

impl RemoteReconnectLadder {
    pub(crate) fn is_in_flight(&self, machine_id: &str) -> bool {
        self.in_flight.contains(machine_id)
    }

    /// The number of the attempt that is opening a link beside the machine's own one.
    pub(crate) fn beside(&self, machine_id: &str) -> Option<u64> {
        self.beside.get(machine_id).copied()
    }

    /// Ends attempt `number` beside a link; `false` when another one took its place since.
    pub(crate) fn end_beside(&mut self, machine_id: &str, number: u64) -> bool {
        let current = self.beside(machine_id) == Some(number);
        if current {
            self.beside.remove(machine_id);
            self.in_flight.remove(machine_id);
            self.attempt_started.remove(machine_id);
            self.runs_to_its_end.remove(machine_id);
        }
        current
    }

    /// `remote_reconnect_admit`.
    fn admit(&mut self, machine_id: &str, automatic: bool) -> bool {
        if !automatic {
            self.reset(machine_id);
        } else if self.in_flight.contains(machine_id) {
            return false;
        }
        self.timers.remove(machine_id);
        self.in_flight.insert(machine_id.to_string());
        self.attempt_started
            .insert(machine_id.to_string(), Instant::now());
        if automatic {
            self.runs_to_its_end.remove(machine_id);
        } else {
            self.runs_to_its_end.insert(machine_id.to_string());
        }
        true
    }

    /// The running attempt found something to install or update.
    pub(crate) fn note_installing(&mut self, machine_id: &str) {
        self.runs_to_its_end.insert(machine_id.to_string());
    }

    /// Whether the machine's running attempt may still be waiting for an answer to the old address
    /// after a change of the network, and is to be started again.
    fn is_stuck_after_a_change(&self, machine_id: &str) -> bool {
        self.attempt_started
            .get(machine_id)
            .is_some_and(|started| started.elapsed() > STUCK_AFTER_A_CHANGE)
            && !self.runs_to_its_end.contains(machine_id)
            && self
                .started_again
                .get(machine_id)
                .is_none_or(|last| last.elapsed() >= STARTED_AGAIN_AT_MOST_EVERY)
    }

    pub(crate) fn rest_beside(&mut self, machine_id: &str, rest: Duration) {
        self.beside_rests
            .insert(machine_id.to_string(), Instant::now() + rest);
    }

    /// Whether the machine is being connected, or will be by itself: right after a start of the app,
    /// too, before the first connection is begun.
    pub(crate) fn is_trying(&self, machine_id: &str) -> bool {
        !self.started || self.is_in_flight(machine_id) || self.timers.contains_key(machine_id)
    }

    fn reset(&mut self, machine_id: &str) {
        self.beside.remove(machine_id);
        self.knocked_in_vain.remove(machine_id);
        self.timers.remove(machine_id);
        self.attempts.remove(machine_id);
        self.in_flight.remove(machine_id);
        self.lost_at.remove(machine_id);
        self.attempt_started.remove(machine_id);
        self.runs_to_its_end.remove(machine_id);
    }
}

/// Where to knock for a saved machine (helpers/remote/knock.rs).
fn door_of(machine_id: &str) -> Option<(String, u16)> {
    gpui_remote_machine_config_from_settings(
        shared_settings::shared_sidebar_settings_snapshot().object(),
        machine_id,
    )
    .and_then(|config| gpui_remote_door(&config))
}

/// Knocks on a thread of its own: a name that doesn't resolve can hold it for a while.
async fn knock(door: (String, u16)) -> bool {
    let (tx, rx) = futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("ghostex-remote-knock".into())
        .spawn(move || {
            let _ = tx.send(gpui_remote_knock(&door));
        });
    spawned.is_ok() && rx.await == Ok(true)
}

/// Up to a tenth more or less, so that several computers and windows don't try in step.
fn with_jitter(wait: Duration) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |now| now.subsec_nanos());
    wait.mul_f64(0.9 + f64::from(nanos % 1000) / 5000.0)
}

/// The saved machines that are not disabled in the sidebar, in Settings order.
fn enabled_remote_machine_ids() -> Vec<String> {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    settings
        .object()
        .get("remoteMachines")
        .and_then(serde_json::Value::as_array)
        .map(|machines| {
            machines
                .iter()
                .filter(|machine| {
                    machine.get("disabled").and_then(serde_json::Value::as_bool) != Some(true)
                })
                .filter_map(gpui_remote_machine_id_from_value)
                .collect()
        })
        .unwrap_or_default()
}

impl GhostexGpuiApp {
    /// Connects every enabled saved machine once per app run (`connectSavedRemoteMachinesOnStartup`),
    /// and after that reconciles the ladder with Settings (`reconcileRemoteMachineRetryTargets`):
    /// a machine that was disabled or removed stops retrying, one that was enabled connects.
    pub(crate) fn remote_reconnect_sync_with_settings(&mut self, cx: &mut gpui::Context<Self>) {
        // The same two moments are when a machine can stop being saved, so its stored last-seen
        // copy goes here too (gx_store/remote_last_seen_prune.rs).
        self.gx_store_prune_remote_last_seen(cx);
        let enabled = enabled_remote_machine_ids();
        let ladder = &mut self.gx_store.remote_reconnect;
        let to_connect: Vec<String> = if !ladder.started {
            ladder.started = true;
            enabled.clone()
        } else {
            let retrying: HashSet<String> = ladder
                .attempts
                .keys()
                .chain(ladder.in_flight.iter())
                .chain(ladder.timers.keys())
                .cloned()
                .collect();
            for machine_id in retrying {
                if !enabled.contains(&machine_id) {
                    ladder.reset(&machine_id);
                }
            }
            enabled
                .iter()
                .filter(|machine_id| !ladder.enabled.contains(*machine_id))
                .cloned()
                .collect()
        };
        ladder.enabled = enabled.into_iter().collect();
        for machine_id in to_connect {
            self.remote_reconnect_start(&machine_id, true, cx);
        }
    }

    /// The first settings pass of this app run, once the store comes up.
    pub(crate) fn remote_reconnect_on_launch(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.gx_store.remote_reconnect.started {
            self.remote_reconnect_sync_with_settings(cx);
        }
    }

    /// Starts one attempt through the connect door.
    fn remote_reconnect_start(
        &mut self,
        machine_id: &str,
        automatic: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut command = serde_json::Map::new();
        command.insert("automatic".into(), automatic.into());
        command.insert("installApproved".into(), false.into());
        command.insert("remoteMachineId".into(), machine_id.into());
        command.insert("type".into(), "reconnectRemoteMachine".into());
        self.handle_gpui_reconnect_remote_machine_message(&command, cx);
    }

    /// The machine tab's connect icon: a manual attempt.
    pub(crate) fn remote_reconnect_from_sidebar(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.remote_reconnect_start(machine_id, false, cx);
    }

    /// Opens another link to a machine whose link is silent, unless one is being opened.
    /// `after_change` is for the first silence after a sleep or on another network, where a try
    /// that is under way may still be waiting for an answer to the old address.
    pub(crate) fn remote_reconnect_beside(
        &mut self,
        machine_id: &str,
        after_change: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let ladder = &mut self.gx_store.remote_reconnect;
        if after_change {
            ladder.beside_rests.remove(machine_id);
            let stuck = ladder.is_stuck_after_a_change(machine_id);
            if let Some(number) = ladder.beside(machine_id).filter(|_| stuck) {
                ladder.end_beside(machine_id, number);
                ladder
                    .started_again
                    .insert(machine_id.to_string(), Instant::now());
            }
        }
        if ladder.in_flight.contains(machine_id)
            || ladder
                .beside_rests
                .get(machine_id)
                .is_some_and(|until| Instant::now() < *until)
            || !enabled_remote_machine_ids()
                .iter()
                .any(|id| id == machine_id)
        {
            return;
        }
        // A machine that is knocked on already keeps being knocked on: what it answers is as good
        // after a change as before it.
        if ladder.knocking_beside.contains(machine_id) {
            return;
        }
        let door =
            door_of(machine_id).filter(|door| ladder.answering_doors.get(machine_id) == Some(door));
        let Some(door) = door else {
            self.remote_reconnect_start_beside(machine_id, cx);
            return;
        };
        ladder.knocking_beside.insert(machine_id.to_string());
        let machine_id = machine_id.to_string();
        cx.spawn(async move |this, cx| {
            loop {
                let answered = knock(door.clone()).await;
                let goes_on = this.update(cx, |this, cx| {
                    let silent = this
                        .remote_gxserver_connections
                        .get(&machine_id)
                        .is_some_and(|connection| connection.silent);
                    if silent && !answered {
                        return true;
                    }
                    let ladder = &mut this.gx_store.remote_reconnect;
                    ladder.knocking_beside.remove(&machine_id);
                    // A link that ended in the meantime is waited for by the ladder.
                    if silent && !ladder.in_flight.contains(&machine_id) {
                        this.remote_reconnect_start_beside(&machine_id, cx);
                    }
                    false
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
                cx.background_executor()
                    .timer(with_jitter(PAUSE_BETWEEN_KNOCKS))
                    .await;
            }
        })
        .detach();
    }

    fn remote_reconnect_start_beside(&mut self, machine_id: &str, cx: &mut gpui::Context<Self>) {
        let ladder = &mut self.gx_store.remote_reconnect;
        ladder.beside_count += 1;
        ladder
            .beside
            .insert(machine_id.to_string(), ladder.beside_count);
        self.remote_reconnect_start(machine_id, true, cx);
    }

    /// Knocks once on a machine that has just connected, to know whether that finds it later: the
    /// way to it may be another one than last time.
    pub(crate) fn remote_reconnect_learn_door(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(door) = door_of(machine_id) else {
            return;
        };
        let machine_id = machine_id.to_string();
        cx.spawn(async move |this, cx| {
            let answered = knock(door.clone()).await;
            let _ = this.update(cx, |this, _| {
                // One that is gone again by now says nothing about the way to it.
                let connected = this
                    .remote_gxserver_connections
                    .get(&machine_id)
                    .is_some_and(|connection| !connection.silent);
                let doors = &mut this.gx_store.remote_reconnect.answering_doors;
                if answered {
                    doors.insert(machine_id, door);
                } else if connected && doors.get(&machine_id) == Some(&door) {
                    doors.remove(&machine_id);
                }
            });
        })
        .detach();
    }

    /// The network came back or is another one: whoever is being waited for may be there now, and
    /// a try that is under way may be waiting for an answer to the old address.
    pub(crate) fn remote_reconnect_waiting_ones_now(&mut self, cx: &mut gpui::Context<Self>) {
        let ladder = &mut self.gx_store.remote_reconnect;
        let stuck: Vec<String> = ladder
            .attempt_started
            .keys()
            .filter(|machine_id| {
                !ladder.beside.contains_key(*machine_id)
                    && ladder.is_stuck_after_a_change(machine_id)
            })
            .cloned()
            .collect();
        let mut waiting: Vec<String> = ladder.timers.keys().cloned().collect();
        for machine_id in stuck {
            ladder
                .started_again
                .insert(machine_id.clone(), Instant::now());
            waiting.push(machine_id);
        }
        for machine_id in &waiting {
            ladder.reset(machine_id);
        }
        for machine_id in waiting {
            let door = door_of(&machine_id);
            let answers = door.is_some()
                && self
                    .gx_store
                    .remote_reconnect
                    .answering_doors
                    .get(&machine_id)
                    == door.as_ref();
            if answers {
                let cause = RetryCause::ComputerGone;
                self.remote_reconnect_schedule(&machine_id, cause, Duration::ZERO, cx);
            } else {
                self.remote_reconnect_start(&machine_id, true, cx);
            }
        }
    }

    /// Makes the next automatic try now when one is waited for.
    pub(crate) fn remote_reconnect_try_now(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if self
            .gx_store
            .remote_reconnect
            .timers
            .contains_key(machine_id)
        {
            self.remote_reconnect_start(machine_id, true, cx);
        }
    }

    /// Called by the connect door for every attempt. A manual attempt resets the ladder; an
    /// automatic one is dropped while another attempt for the machine is still running. Returns
    /// whether the attempt may go ahead.
    pub(crate) fn remote_reconnect_admit(&mut self, machine_id: &str, automatic: bool) -> bool {
        self.gx_store.remote_reconnect.admit(machine_id, automatic)
    }

    /// Every status transition of a machine, from the status funnel.
    pub(crate) fn remote_reconnect_on_status(
        &mut self,
        machine_id: &str,
        state: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let ladder = &mut self.gx_store.remote_reconnect;
        if state == "connected" || is_stop_state(state) {
            ladder.reset(machine_id);
        } else if is_progress_state(state) {
            ladder.in_flight.insert(machine_id.to_string());
            ladder.timers.remove(machine_id);
        } else if is_retry_state(state) && ladder.beside.contains_key(machine_id) {
            // The link ended while another was being opened beside it, which goes on as its
            // reconnect.
        } else if is_retry_state(state) {
            ladder.in_flight.remove(machine_id);
            let last_try_took = ladder
                .attempt_started
                .remove(machine_id)
                .map(|started| started.elapsed())
                .unwrap_or_default();
            self.remote_reconnect_schedule(machine_id, retry_cause(state), last_try_took, cx);
        }
    }

    /// `scheduleRemoteReconnect`: arms the next try (`reconnect_schedule.rs` says when), unless an
    /// attempt or a timer is already pending or the machine is no longer an enabled saved machine.
    fn remote_reconnect_schedule(
        &mut self,
        machine_id: &str,
        cause: RetryCause,
        last_try_took: Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        let ladder = &mut self.gx_store.remote_reconnect;
        if ladder.in_flight.contains(machine_id) || ladder.timers.contains_key(machine_id) {
            return;
        }
        if !enabled_remote_machine_ids()
            .iter()
            .any(|id| id == machine_id)
        {
            ladder.reset(machine_id);
            return;
        }
        let attempts = ladder.attempts.get(machine_id).copied().unwrap_or(0);
        let gone_for = ladder
            .lost_at
            .entry(machine_id.to_string())
            .or_insert_with(Instant::now)
            .elapsed();
        let door = door_of(machine_id)
            .filter(|_| cause == RetryCause::ComputerGone)
            .filter(|_| !ladder.knocked_in_vain.contains(machine_id))
            // Behind an address of this computer a helper looks for the other one at every knock.
            .filter(|(host, _)| gone_for < QUICK_TRIES_FOR || host != "127.0.0.1");
        let answers_knocks =
            door.is_some() && ladder.answering_doors.get(machine_id) == door.as_ref();
        let delay = with_jitter(wait_before_next_try(
            cause,
            attempts,
            gone_for,
            last_try_took,
            answers_knocks,
        ));
        ladder.timer_generation += 1;
        let generation = ladder.timer_generation;
        ladder.timers.insert(machine_id.to_string(), generation);
        let machine_id = machine_id.to_string();
        cx.spawn(async move |this, cx| {
            let due = Instant::now() + delay;
            let mut answered = false;
            let mut knock_at_once = answers_knocks;
            while let Some(left) = due.checked_duration_since(Instant::now()) {
                let pause = if std::mem::take(&mut knock_at_once) {
                    Duration::ZERO
                } else {
                    door.as_ref().map_or(left, |_| {
                        with_jitter(wait_before_next_knock(gone_for)).min(left)
                    })
                };
                cx.background_executor().timer(pause).await;
                let waiting = this.update(cx, |this, _| {
                    this.gx_store.remote_reconnect.timers.get(&machine_id) == Some(&generation)
                });
                if !waiting.unwrap_or(false) {
                    return;
                }
                let left = due.saturating_duration_since(Instant::now());
                if let Some(door) = door.clone().filter(|_| !left.is_zero()) {
                    // A name that takes long to look up, or a door that opens slowly, doesn't
                    // hold up the full try.
                    let timer = cx.background_executor().timer(left);
                    if let Either::Left((true, _)) =
                        futures::future::select(Box::pin(knock(door)), timer).await
                    {
                        answered = true;
                        break;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                let ladder = &mut this.gx_store.remote_reconnect;
                if ladder.timers.get(&machine_id) != Some(&generation) {
                    return;
                }
                if answered {
                    // Until it connects, so that one that answers but lets nobody in isn't tried
                    // more often than one that can't be knocked on.
                    ladder.knocked_in_vain.insert(machine_id.clone());
                }
                ladder.timers.remove(&machine_id);
                if !enabled_remote_machine_ids().contains(&machine_id) {
                    ladder.reset(&machine_id);
                    return;
                }
                ladder.attempts.insert(machine_id.clone(), attempts + 1);
                this.remote_reconnect_start(&machine_id, true, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ladder whose attempt for "mac" has run for three seconds.
    fn ladder_with_an_attempt(automatic: bool) -> RemoteReconnectLadder {
        let mut ladder = RemoteReconnectLadder::default();
        assert!(ladder.admit("mac", automatic));
        began(&mut ladder, Duration::from_secs(3));
        ladder
    }

    fn began(ladder: &mut RemoteReconnectLadder, ago: Duration) {
        let started = Instant::now().checked_sub(ago).expect("a while ago");
        ladder.attempt_started.insert("mac".into(), started);
    }

    #[test]
    fn only_an_automatic_attempt_is_started_again_after_a_change() {
        assert!(ladder_with_an_attempt(true).is_stuck_after_a_change("mac"));
        assert!(!ladder_with_an_attempt(false).is_stuck_after_a_change("mac"));
        // One that has just begun asks at the new address already.
        let mut ladder = RemoteReconnectLadder::default();
        assert!(ladder.admit("mac", true));
        assert!(!ladder.is_stuck_after_a_change("mac"));
        assert!(!ladder.admit("mac", true));
    }

    #[test]
    fn an_attempt_that_installs_runs_to_its_end() {
        let mut ladder = ladder_with_an_attempt(true);
        ladder.note_installing("mac");
        assert!(!ladder.is_stuck_after_a_change("mac"));
        // The next one is an ordinary one again.
        ladder.reset("mac");
        assert!(ladder.admit("mac", true));
        began(&mut ladder, Duration::from_secs(3));
        assert!(ladder.is_stuck_after_a_change("mac"));
    }

    #[test]
    fn a_network_that_comes_and_goes_lets_an_attempt_finish() {
        let mut ladder = ladder_with_an_attempt(true);
        ladder.started_again.insert("mac".into(), Instant::now());
        ladder.reset("mac");
        assert!(ladder.admit("mac", true));
        began(&mut ladder, Duration::from_secs(3));
        assert!(!ladder.is_stuck_after_a_change("mac"));
        let before = Instant::now().checked_sub(STARTED_AGAIN_AT_MOST_EVERY);
        ladder
            .started_again
            .insert("mac".into(), before.expect("a while ago"));
        assert!(ladder.is_stuck_after_a_change("mac"));
    }
}
