//! Shared transport-level reachability circuit-breaker for connected computers.
//!
//! Tracks consecutive transport failures (`unreachable`, TCP connect timeout, connection refused —
//! never 4xx/5xx application replies or `AccessOff`) per `server_id` and applies an exponential
//! cooldown (`5s -> 10s -> 20s -> 40s -> 60s -> cap 120s`) so background pollers and relayed
//! background reads fast-fail in 0 ms instead of repeatedly blocking on dead sockets.
//!
//! Recovery is immediate (0 ms) whenever a peer registers, receives a grant, succeeds in mesh sync,
//! sends an incoming pair/mesh message, or answers any forwarded request.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Exponential cooldown steps in seconds: `5s -> 10s -> 20s -> 40s -> 60s -> cap 120s`.
const COOLDOWN_SECS: &[u64] = &[5, 10, 20, 40, 60, 120];
/// Drop expired failure streaks that have been untouched for this long so idle peers start fresh.
const STALE_FAILURE_TTL: Duration = Duration::from_secs(10 * 60);
/// Keep the recovery-epoch map bounded if many transient server ids are seen.
const MAX_IDLE_ENTRIES: usize = 256;
/// Global monotonic recovery epoch so idle-map eviction never resets an epoch back to a value
/// previously observed by a poller or in-flight attempt.
static NEXT_RECOVERY_EPOCH: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct PeerReachability {
    consecutive_failures: u32,
    cooldown_until: Option<Instant>,
    recovery_epoch: u64,
}

fn state() -> MutexGuard<'static, HashMap<String, PeerReachability>> {
    static STATE: OnceLock<Mutex<HashMap<String, PeerReachability>>> = OnceLock::new();
    STATE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Cooldown duration for the given consecutive transport failure count (`1 -> 5s`, ..., `6+ -> 120s`).
pub(crate) fn cooldown_for_failures(consecutive_failures: u32) -> Duration {
    let index = consecutive_failures.saturating_sub(1) as usize;
    let secs = COOLDOWN_SECS
        .get(index)
        .copied()
        .unwrap_or(*COOLDOWN_SECS.last().unwrap_or(&120));
    Duration::from_secs(secs)
}

/// Remaining cooldown duration for `server_id`, or `None` when it may be probed now.
pub(crate) fn cooldown_remaining(server_id: &str) -> Option<Duration> {
    if server_id.is_empty() {
        return None;
    }
    let map = state();
    let until = map.get(server_id)?.cooldown_until?;
    until
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
}

/// Whether `server_id` is currently inside an offline transport cooldown window.
pub(crate) fn in_cooldown(server_id: &str) -> bool {
    cooldown_remaining(server_id).is_some()
}

/// Monotonic counter bumped on every `record_success` for `server_id`, letting pollers with
/// their own retry timers notice instant recovery from registration, grants, mesh, or relays.
pub(crate) fn recovery_epoch(server_id: &str) -> u64 {
    if server_id.is_empty() {
        return 0;
    }
    state()
        .get(server_id)
        .map_or(0, |entry| entry.recovery_epoch)
}

/// Records a transport-level unreachable failure for `server_id` and returns the active cooldown.
///
/// Ignores stale failures whose `started_epoch` has already been superseded by a newer recovery
/// (`record_success`) so an in-flight failure from an old connection cannot put a freshly
/// recovered peer back into cooldown.
///
/// Concurrent in-flight failures that land while a cooldown is already active do not double-step
/// the backoff ladder; the next step escalates only after the current cooldown window expires and
/// a subsequent probe fails again.
pub(crate) fn record_transport_failure(server_id: &str, started_epoch: u64) -> Duration {
    if server_id.is_empty() {
        return Duration::ZERO;
    }
    let mut map = state();
    let now = Instant::now();
    for entry in map.values_mut() {
        if let Some(until) = entry.cooldown_until {
            if now.saturating_duration_since(until) >= STALE_FAILURE_TTL {
                entry.consecutive_failures = 0;
                entry.cooldown_until = None;
            }
        }
    }
    if map.get(server_id).map_or(0, |entry| entry.recovery_epoch) != started_epoch {
        return Duration::ZERO;
    }
    let entry = map.entry(server_id.to_string()).or_default();
    if let Some(until) = entry.cooldown_until {
        if let Some(remaining) = until.checked_duration_since(now) {
            if !remaining.is_zero() {
                return remaining;
            }
        }
    }
    entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
    let cooldown = cooldown_for_failures(entry.consecutive_failures);
    entry.cooldown_until = Some(now + cooldown);
    cooldown
}

/// Clears any offline cooldown for `server_id` immediately (0 ms recovery) and returns the new
/// monotonic `recovery_epoch`.
pub(crate) fn record_success(server_id: &str) -> u64 {
    if server_id.is_empty() {
        return 0;
    }
    let mut map = state();
    let epoch = NEXT_RECOVERY_EPOCH.fetch_add(1, Ordering::Relaxed);
    let entry = map.entry(server_id.to_string()).or_default();
    entry.consecutive_failures = 0;
    entry.cooldown_until = None;
    entry.recovery_epoch = epoch;
    if map.len() > MAX_IDLE_ENTRIES {
        map.retain(|id, peer| id == server_id || peer.cooldown_until.is_some());
    }
    epoch
}

/// Whether a relayed endpoint is a background read/poll call that should fast-fail with
/// `502 computerUnreachable` during an active cooldown. Explicit user-initiated writes and
/// actions (`sendSessionChatMessage`, `create*`, `wakeSession`, etc.) return `false` so they
/// bypass cooldown and probe the peer immediately.
pub(crate) fn is_background_read_route(forwarded: &str) -> bool {
    matches!(
        forwarded,
        "/api/readPresentationSnapshot"
            | crate::free_computers::READ_ENDPOINT
            | crate::accounts::reset_asks::READ_ENDPOINT
            | "/api/readSidebarHud"
            | "/api/listProjects"
            | "/api/listRecentProjects"
            | "/api/listSessions"
            | "/api/findSessions"
            | "/api/listCoordinators"
            | "/api/readCoordinatorRunningThreads"
            | "/api/listAgentTypes"
            | "/api/readSessionChat"
            | "/api/readSessionChatQueue"
            | "/api/readSessionText"
            | "/api/readSessionTerminalTail"
            | "/api/readProjectGitState"
            | "/api/readAgentHookStatus"
    )
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    state().clear();
}
