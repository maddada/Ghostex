//! The connected computers' sessions in the tray menu, below this computer's, as the app's menu bar
//! list showed them. Each computer is read in the background: the tray reads its status every few
//! seconds and must never wait on a slow tunnel, so a status answers with the last read and starts
//! the next one when that is old.

use std::{
    borrow::Cow,
    collections::HashMap,
    io::Read as IoRead,
    sync::{Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    connected_computers::ConnectedComputer,
    constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION},
};

/// Active / recently changed computer polling cadence.
const READ_EVERY_ACTIVE: Duration = Duration::from_secs(5);
/// First idle backoff step when a remote computer has no working/waiting sessions and did not change.
const READ_EVERY_IDLE_STEP: Duration = Duration::from_secs(10);
/// Steady idle polling cap for an unchanged remote computer with no working/waiting sessions.
const READ_EVERY_IDLE_MAX: Duration = Duration::from_secs(15);
/// Exponential retry backoff steps (seconds) for an unreachable connected computer.
const RETRY_BACKOFF_SECS: &[u64] = &[15, 30, 60, 120];
/// Per-request timeout matching `crate::server::remote_rpc`.
const REMOTE_READ_TIMEOUT: Duration = Duration::from_secs(15);
/// Safety cap on a remote presentation snapshot HTTP body.
const MAX_REMOTE_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;
/// At most this many computers are listed.
const MAX_COMPUTERS: usize = 8;

/// What one computer's last read gave, already grouped for the tray menu so every 2.5 s poll
/// does not clone and re-group unchanged remote rows.
#[derive(Clone)]
pub(super) enum Read {
    Grouped(super::status::Grouped),
    /// Why it could not be read, as the menu says it.
    Unavailable(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ResultFingerprint {
    len: usize,
    sha256: [u8; 32],
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ConnectionStamp([u8; 32]);

impl ConnectionStamp {
    fn of(computer: &ConnectedComputer) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(computer.base_url.as_bytes());
        hasher.update([0u8, u8::from(computer.agent_access)]);
        if let Some(waiting) = computer.waiting_message() {
            hasher.update(waiting.as_bytes());
        }
        hasher.update([0u8]);
        hasher.update(computer.token().as_bytes());
        Self(hasher.finalize().into())
    }
}

struct Entry {
    at: Instant,
    read: Option<Read>,
    reading: bool,
    /// Broadcast mode as `read`'s titles were masked under (tray/broadcast.rs).
    broadcast: bool,
    connection_stamp: ConnectionStamp,
    result_fingerprint: Option<ResultFingerprint>,
    revision: Option<i64>,
    unchanged_streak: u32,
    failure_streak: u32,
    last_recovery_epoch: u64,
}

fn cache() -> MutexGuard<'static, HashMap<String, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn retry_interval(failure_streak: u32) -> Duration {
    let index = failure_streak.saturating_sub(1) as usize;
    let secs = RETRY_BACKOFF_SECS
        .get(index)
        .copied()
        .unwrap_or(*RETRY_BACKOFF_SECS.last().unwrap_or(&120));
    Duration::from_secs(secs)
}

fn next_read_interval(read: &Read, unchanged_streak: u32, failure_streak: u32) -> Duration {
    match read {
        Read::Unavailable(_) => retry_interval(failure_streak),
        Read::Grouped(grouped) => {
            if grouped.working > 0 || grouped.needs_you > 0 || unchanged_streak == 0 {
                READ_EVERY_ACTIVE
            } else if unchanged_streak == 1 {
                READ_EVERY_IDLE_STEP
            } else {
                READ_EVERY_IDLE_MAX
            }
        }
    }
}

/// Connected computers past `MAX_COMPUTERS`, which the menu only counts.
pub(super) fn left_out() -> usize {
    crate::connected_computers::list()
        .len()
        .saturating_sub(MAX_COMPUTERS)
}

/// The connected computers with their last read for the requested `broadcast` masking state,
/// starting a new read of each one that is due. A computer not read yet (or whose cached read was
/// prepared under the opposite Broadcast mode state) is left out until its fresh read lands.
pub(super) fn connected(broadcast: bool) -> Vec<(ConnectedComputer, Read)> {
    let computers: Vec<ConnectedComputer> = crate::connected_computers::list()
        .into_iter()
        .take(MAX_COMPUTERS)
        .collect();
    let mut entries = cache();
    entries.retain(|server_id, _| {
        computers
            .iter()
            .any(|computer| computer.server_id == *server_id)
    });
    let mut listed = Vec::new();
    for computer in computers {
        let stamp = ConnectionStamp::of(&computer);
        let current_epoch = crate::connected_computers::reachability::route_recovery_epoch(
            &computer.server_id,
            crate::connected_computers::reachability::Route::Direct,
        );
        let entry = entries
            .entry(computer.server_id.clone())
            .or_insert_with(|| Entry {
                at: Instant::now(),
                read: None,
                reading: false,
                broadcast,
                connection_stamp: stamp,
                result_fingerprint: None,
                revision: None,
                unchanged_streak: 0,
                failure_streak: 0,
                last_recovery_epoch: current_epoch,
            });
        // A read whose titles were masked for the other Broadcast mode state is not shown: the
        // computer waits for its next read, as one not read yet does.
        let broadcast_changed = entry.broadcast != broadcast;
        if broadcast_changed {
            entry.read = None;
            entry.broadcast = broadcast;
            entry.result_fingerprint = None;
            entry.revision = None;
            entry.unchanged_streak = 0;
        }
        let connection_changed = entry.connection_stamp != stamp;
        let recovered = (entry.failure_streak > 0
            || matches!(entry.read, Some(Read::Unavailable(_))))
            && entry.last_recovery_epoch != current_epoch;
        if connection_changed || recovered {
            entry.connection_stamp = stamp;
            entry.result_fingerprint = None;
            entry.revision = None;
            entry.unchanged_streak = 0;
            entry.failure_streak = 0;
            entry.last_recovery_epoch = current_epoch;
        }
        // Tray polls direct HTTP endpoints (`computer.base_url`): mesh/pair-only entries without
        // a direct tunnel URL cannot be read here, so settle them immediately without spawning.
        let needs_network = computer.agent_access && computer.waiting_message().is_none();
        if needs_network && computer.base_url.is_empty() {
            entry.read = Some(Read::Unavailable("Can't be reached"));
            entry.at = Instant::now();
            if let Some(read) = entry.read.clone() {
                listed.push((computer, read));
            }
            continue;
        }
        let in_cooldown = needs_network
            && !connection_changed
            && !recovered
            && crate::connected_computers::reachability::in_cooldown(
                &computer.server_id,
                crate::connected_computers::reachability::Route::Direct,
            );
        if in_cooldown {
            if entry.read.is_none() {
                entry.read = Some(Read::Unavailable("Can't be reached"));
                entry.at = Instant::now();
            }
            if let Some(read) = entry.read.clone() {
                listed.push((computer, read));
            }
            continue;
        }
        let due = broadcast_changed
            || connection_changed
            || recovered
            || match &entry.read {
                None => true,
                Some(read) => {
                    entry.at.elapsed()
                        >= next_read_interval(read, entry.unchanged_streak, entry.failure_streak)
                }
            };
        if due && !entry.reading {
            entry.reading = true;
            let prev_fingerprint = entry.result_fingerprint;
            let reading = computer.clone();
            let started_epoch = current_epoch;
            tokio::task::spawn_blocking(move || {
                struct ReadingResetGuard<'a> {
                    server_id: &'a str,
                    completed: bool,
                }
                impl Drop for ReadingResetGuard<'_> {
                    fn drop(&mut self) {
                        if !self.completed {
                            if let Some(entry) = cache().get_mut(self.server_id) {
                                entry.reading = false;
                            }
                        }
                    }
                }
                let mut reset_guard = ReadingResetGuard {
                    server_id: &reading.server_id,
                    completed: false,
                };
                let read_broadcast = super::broadcast::broadcast_on();
                let effective_prev_fp = if read_broadcast == broadcast {
                    prev_fingerprint
                } else {
                    None
                };
                let (outcome, self_epoch) =
                    read_cached(&reading, effective_prev_fp, read_broadcast, started_epoch);
                let current_broadcast = super::broadcast::broadcast_on();
                let settled_epoch = crate::connected_computers::reachability::route_recovery_epoch(
                    &reading.server_id,
                    crate::connected_computers::reachability::Route::Direct,
                );
                if let Some(entry) = cache().get_mut(&reading.server_id) {
                    entry.reading = false;
                    // Drop stale results if connectivity or Broadcast mode changed while the
                    // request was in flight.
                    if entry.connection_stamp == stamp
                        && entry.broadcast == read_broadcast
                        && current_broadcast == read_broadcast
                    {
                        entry.at = Instant::now();
                        match outcome {
                            ReadOutcome::Unchanged => {
                                entry.last_recovery_epoch = settled_epoch;
                                entry.unchanged_streak = entry.unchanged_streak.saturating_add(1);
                                entry.failure_streak = 0;
                            }
                            ReadOutcome::Updated {
                                grouped,
                                revision,
                                fingerprint,
                            } => {
                                entry.last_recovery_epoch = settled_epoch;
                                let same_state = matches!(
                                    &entry.read,
                                    Some(Read::Grouped(prev)) if *prev == grouped
                                ) && (revision.is_none()
                                    || entry.revision == revision);
                                entry.unchanged_streak = if same_state {
                                    entry.unchanged_streak.saturating_add(1)
                                } else {
                                    0
                                };
                                entry.failure_streak = 0;
                                entry.revision = revision;
                                entry.result_fingerprint = fingerprint;
                                entry.read = Some(Read::Grouped(grouped));
                            }
                            ReadOutcome::Unavailable(reason) => {
                                // Preserve the pre-request epoch (or this attempt's own HTTP
                                // reply epoch if it answered 5xx/404 before failing) so any
                                // external recovery while this read was in flight stays visible
                                // to the next tick without self-triggering on 5xx replies.
                                entry.last_recovery_epoch = self_epoch.unwrap_or(started_epoch);
                                entry.read = Some(Read::Unavailable(reason));
                                entry.result_fingerprint = None;
                                entry.revision = None;
                                entry.unchanged_streak = 0;
                                entry.failure_streak = entry.failure_streak.saturating_add(1);
                            }
                        }
                    }
                }
                reset_guard.completed = true;
            });
        }
        if let Some(read) = entry.read.clone() {
            listed.push((computer, read));
        }
    }
    listed
}

enum ReadOutcome {
    Unchanged,
    Updated {
        grouped: super::status::Grouped,
        revision: Option<i64>,
        fingerprint: Option<ResultFingerprint>,
    },
    Unavailable(&'static str),
}

enum FetchSnapshot {
    Bytes(Vec<u8>),
    /// Peer does not support `/api/readPresentationSnapshot` (404) or its snapshot exceeded the
    /// response size cap; fall back to slim `/api/listProjects` + `/api/listSessions`.
    Fallback,
    Failed,
}

/// Fetches a connected computer's cached presentation snapshot in a single HTTP request with
/// `"iconRefs": true` (served zero-clone from `http_icon_refs_snapshot` on current peers), checks
/// the raw `"result"` slice fingerprint before parsing, and deserializes only the handful of tray
/// fields directly into `Grouped` with zero `serde_json::Value` DOM or `rows_only_of_remote` work.
/// Falls back to slim `/api/listProjects` + `/api/listSessions` if a peer answers 404 or exceeds
/// `MAX_REMOTE_SNAPSHOT_BYTES`.
fn read_cached(
    computer: &ConnectedComputer,
    prev_fingerprint: Option<ResultFingerprint>,
    broadcast: bool,
    started_epoch: u64,
) -> (ReadOutcome, Option<u64>) {
    if computer.waiting_message().is_some() {
        return (ReadOutcome::Unavailable("Waiting for approval"), None);
    }
    // A computer registers its address only while Agent access is on for it (Settings > Devices).
    if !computer.agent_access {
        return (ReadOutcome::Unavailable("Agent access is off"), None);
    }
    let (fetched, self_epoch) = fetch_remote_snapshot_bytes(computer, started_epoch);
    let outcome = match fetched {
        FetchSnapshot::Bytes(bytes) => {
            parse_remote_snapshot_bytes(&bytes, prev_fingerprint, broadcast)
        }
        FetchSnapshot::Fallback => read_legacy_lists(computer, broadcast),
        FetchSnapshot::Failed => ReadOutcome::Unavailable("Can't be reached"),
    };
    (outcome, self_epoch)
}

/// Compatibility fallback for any older peer that does not expose `/api/readPresentationSnapshot`.
fn read_legacy_lists(computer: &ConnectedComputer, broadcast: bool) -> ReadOutcome {
    let list = |key: &str, answer: Option<Value>| answer?.get(key)?.as_array().cloned();
    let projects = crate::server::remote_rpc(
        computer,
        "/api/listProjects",
        json!({ "slim": true, "mutes": true }),
    )
    .and_then(crate::inbox_list::take_marked_projects);
    let sessions = list(
        "sessions",
        crate::server::remote_rpc(
            computer,
            "/api/listSessions",
            json!({ "includeStopped": false, "slim": true }),
        ),
    );
    match (projects, sessions) {
        (Some(projects), Some(sessions)) => {
            let now = chrono::Utc::now().timestamp_millis();
            let rows =
                crate::live_activity::runtime::rows_only_of_remote(&projects, &sessions, now);
            ReadOutcome::Updated {
                grouped: super::status::grouped_with_broadcast(&rows, broadcast),
                revision: None,
                fingerprint: None,
            }
        }
        _ => ReadOutcome::Unavailable("Can't be reached"),
    }
}

fn fetch_remote_snapshot_bytes(
    computer: &ConnectedComputer,
    started_epoch: u64,
) -> (FetchSnapshot, Option<u64>) {
    // The grant goes only to a listener of this account: once the tunnel drops, its port could be
    // someone else's (ghostex_paths::loopback_owner, as coordinator_remote_runtime.rs does).
    if ghostex_paths::loopback_owner::check_url(&computer.base_url).is_err() {
        return (FetchSnapshot::Failed, None);
    }
    // Intentionally omit `"slim": true`: `!slim && iconRefs` hits the remote peer's `OnceLock`
    // zero-clone `http_icon_refs_snapshot()` instead of cloning the whole snapshot tree per poll.
    let body = format!(
        r#"{{"params":{{"iconRefs":true}},"protocolVersion":{GXSERVER_PROTOCOL_VERSION}}}"#
    );
    let (response, self_epoch) = match crate::http_agent::answering_agent()
        .post(format!(
            "{}/api/readPresentationSnapshot",
            computer.base_url
        ))
        .header("authorization", format!("Bearer {}", computer.token()))
        .header("content-type", "application/json")
        .header(
            GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .timeout_global(Some(REMOTE_READ_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .send(body)
    {
        Ok(response) => {
            let epoch = crate::connected_computers::reachability::record_success(
                &computer.server_id,
                crate::connected_computers::reachability::Route::Direct,
            );
            (response, Some(epoch))
        }
        Err(error) => {
            if crate::http_agent::never_connected(&error) {
                crate::connected_computers::reachability::record_transport_failure(
                    &computer.server_id,
                    crate::connected_computers::reachability::Route::Direct,
                    started_epoch,
                );
            }
            return (FetchSnapshot::Failed, None);
        }
    };
    if response.status().as_u16() == 404 {
        return (FetchSnapshot::Fallback, self_epoch);
    }
    if !response.status().is_success() {
        return (FetchSnapshot::Failed, self_epoch);
    }
    let hint = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.parse::<usize>().ok())
        .unwrap_or(16 * 1024)
        .min(512 * 1024);
    let mut bytes = Vec::with_capacity(hint);
    if response
        .into_body()
        .into_reader()
        .take(MAX_REMOTE_SNAPSHOT_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return (FetchSnapshot::Failed, self_epoch);
    }
    if (bytes.len() as u64) > MAX_REMOTE_SNAPSHOT_BYTES {
        return (FetchSnapshot::Fallback, self_epoch);
    }
    (FetchSnapshot::Bytes(bytes), self_epoch)
}

/// Extracts the top-level `"result":{...}` suffix of a standard `RpcSuccessOf` envelope
/// (`{"ok":true,"product":...,"requestId":...,"result":{...}}`), excluding the per-request
/// `requestId` so byte-identical cached snapshots skip JSON parsing completely.
fn extract_result_slice(bytes: &[u8]) -> Option<&[u8]> {
    if !bytes.starts_with(b"{\"ok\":true,") {
        return None;
    }
    const NEEDLE: &[u8] = b",\"result\":{";
    let prefix_end = bytes.len().min(512);
    let prefix = &bytes[..prefix_end];
    let pos = prefix
        .windows(NEEDLE.len())
        .position(|window| window == NEEDLE)?;
    // Ensure we stayed at the top-level envelope object before `"result"`.
    if bytes[1..pos]
        .iter()
        .any(|b| matches!(b, b'{' | b'}' | b'[' | b']'))
    {
        return None;
    }
    Some(&bytes[pos + 1..])
}

/// Scans past a JSON string literal starting at `bytes[start] == b'"'`, returning the index right
/// after its closing unescaped quote.
fn skip_json_string(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// Scans past any JSON value starting at `bytes[start]`, returning the index right after the value.
fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    match first {
        b'"' => skip_json_string(bytes, start),
        b'{' | b'[' => {
            let mut i = start + 1;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                match bytes[i] {
                    b'"' => i = skip_json_string(bytes, i)?,
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            (depth == 0).then_some(i)
        }
        _ => {
            let mut i = start;
            while i < bytes.len()
                && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            {
                i += 1;
            }
            (i > start).then_some(i)
        }
    }
}

/// Finds the byte range `(val_start, val_end)` of the top-level `snapshot.generatedAt` JSON string
/// value inside `"result":{"snapshot":{...}}` so unchanged idle snapshots rebuilt after the remote
/// 5-second snapshot cache TTL still hit the zero-parse fingerprint shortcut while every field that
/// can affect tray state remains hashed.
fn locate_snapshot_generated_at_value(result_slice: &[u8]) -> Option<(usize, usize)> {
    const PREFIX: &[u8] = b"\"result\":{\"snapshot\":{";
    if !result_slice.starts_with(PREFIX) {
        return None;
    }
    let mut i = PREFIX.len();
    let skip_ws = |idx: &mut usize| {
        while *idx < result_slice.len()
            && matches!(result_slice[*idx], b' ' | b'\t' | b'\r' | b'\n')
        {
            *idx += 1;
        }
    };
    loop {
        skip_ws(&mut i);
        match result_slice.get(i)? {
            b'}' => return None,
            b',' => {
                i += 1;
                continue;
            }
            b'"' => {
                let key_start = i + 1;
                let key_after = skip_json_string(result_slice, i)?;
                let key = &result_slice[key_start..key_after - 1];
                i = key_after;
                skip_ws(&mut i);
                if result_slice.get(i) != Some(&b':') {
                    return None;
                }
                i += 1;
                skip_ws(&mut i);
                if key == b"generatedAt" && result_slice.get(i) == Some(&b'"') {
                    let val_end = skip_json_string(result_slice, i)?;
                    return Some((i, val_end));
                }
                i = skip_json_value(result_slice, i)?;
            }
            _ => return None,
        }
    }
}

fn fingerprint_result(slice: &[u8]) -> ResultFingerprint {
    let mut hasher = Sha256::new();
    let normalized_len =
        if let Some((val_start, val_end)) = locate_snapshot_generated_at_value(slice) {
            hasher.update(&slice[..val_start]);
            hasher.update(b"\"\"");
            hasher.update(&slice[val_end..]);
            slice.len() - (val_end - val_start) + 2
        } else {
            hasher.update(slice);
            slice.len()
        };
    ResultFingerprint {
        len: normalized_len,
        sha256: hasher.finalize().into(),
    }
}

#[derive(Deserialize)]
struct SnapshotEnvelope<'a> {
    #[serde(default)]
    ok: Option<bool>,
    #[serde(borrow, default)]
    result: Option<SnapshotResult<'a>>,
}

#[derive(Deserialize)]
struct SnapshotResult<'a> {
    #[serde(borrow, default)]
    snapshot: Option<TrayPresentationSnapshot<'a>>,
}

#[derive(Deserialize)]
struct TrayPresentationSnapshot<'a> {
    #[serde(default)]
    revision: Option<i64>,
    #[serde(borrow, default)]
    projects: Vec<TrayPresentationProject<'a>>,
    #[serde(borrow, default)]
    sessions: Vec<TrayPresentationSession<'a>>,
}

#[derive(Deserialize)]
struct TrayPresentationProject<'a> {
    #[serde(rename = "projectId", borrow, default)]
    project_id: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    title: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    name: Option<Cow<'a, str>>,
    #[serde(default)]
    muted: Option<bool>,
    #[serde(rename = "mutedBySpace", default)]
    muted_by_space: Option<bool>,
}

#[derive(Default)]
struct AttentionKind<'a>(Option<Cow<'a, str>>);

impl<'de: 'a, 'a> serde::Deserialize<'de> for AttentionKind<'a> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = AttentionKind<'de>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an optional attention object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut kind: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if key == "kind" {
                        kind = map.next_value::<Option<Cow<'de, str>>>()?;
                    } else {
                        let _ = map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(AttentionKind(kind))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(AttentionKind(None))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(AttentionKind(None))
            }

            fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                deserializer.deserialize_any(self)
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(AttentionKind(None))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(AttentionKind(None))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(AttentionKind(None))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(AttentionKind(None))
            }

            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(AttentionKind(None))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(AttentionKind(None))
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Deserialize)]
struct TrayPresentationSession<'a> {
    #[serde(rename = "projectId", borrow, default)]
    project_id: Option<Cow<'a, str>>,
    #[serde(rename = "sessionId", borrow, default)]
    session_id: Option<Cow<'a, str>>,
    #[serde(rename = "lifecycleState", borrow, default)]
    lifecycle_state: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    activity: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    attention: AttentionKind<'a>,
    #[serde(rename = "awaitingApproval", default)]
    awaiting_approval: Option<bool>,
    #[serde(rename = "awaitingAnswer", default)]
    awaiting_answer: Option<bool>,
    #[serde(rename = "pendingQuestionCount", default)]
    pending_question_count: Option<f64>,
    #[serde(rename = "displayTitle", borrow, default)]
    display_title: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    title: Option<Cow<'a, str>>,
    #[serde(rename = "updatedAt", borrow, default)]
    updated_at: Option<Cow<'a, str>>,
    /// A subworker (agents/subworker_links/), the session it nests under, and a thread's coordinator.
    #[serde(rename = "isSubworker", default)]
    is_subworker: Option<bool>,
    #[serde(rename = "leadSessionId", borrow, default)]
    lead_session_id: Option<Cow<'a, str>>,
    #[serde(rename = "coordinatorSessionId", borrow, default)]
    coordinator_session_id: Option<Cow<'a, str>>,
}

/// The sessions there that show a subworker's approval as their own: its opener's coordinator, else
/// its opener.
fn waiting_openers<'a>(snapshot: &'a TrayPresentationSnapshot<'_>) -> Vec<&'a str> {
    snapshot
        .sessions
        .iter()
        .filter(|session| {
            session.is_subworker == Some(true) && session.awaiting_approval == Some(true)
        })
        .filter_map(|session| session.lead_session_id.as_deref())
        .map(|opener| {
            snapshot
                .sessions
                .iter()
                .find(|session| session.session_id.as_deref() == Some(opener))
                .and_then(|session| session.coordinator_session_id.as_deref())
                .unwrap_or(opener)
        })
        .collect()
}

fn parse_remote_snapshot_bytes(
    bytes: &[u8],
    prev_fingerprint: Option<ResultFingerprint>,
    broadcast: bool,
) -> ReadOutcome {
    let fingerprint = extract_result_slice(bytes).map(fingerprint_result);
    if fingerprint.is_some() && fingerprint == prev_fingerprint {
        return ReadOutcome::Unchanged;
    }
    let Ok(envelope) = serde_json::from_slice::<SnapshotEnvelope<'_>>(bytes) else {
        return ReadOutcome::Unavailable("Can't be reached");
    };
    if envelope.ok == Some(false) {
        return ReadOutcome::Unavailable("Can't be reached");
    }
    let Some(snapshot) = envelope.result.and_then(|result| result.snapshot) else {
        return ReadOutcome::Unavailable("Can't be reached");
    };
    let grouped = grouped_from_snapshot(&snapshot, broadcast);
    ReadOutcome::Updated {
        grouped,
        revision: snapshot.revision,
        fingerprint,
    }
}

fn grouped_from_snapshot(
    snapshot: &TrayPresentationSnapshot<'_>,
    broadcast: bool,
) -> super::status::Grouped {
    let mut project_names: HashMap<&str, &str> = HashMap::with_capacity(snapshot.projects.len());
    let shown = |project: &&TrayPresentationProject<'_>| {
        project.muted != Some(true) && project.muted_by_space != Some(true)
    };
    for project in snapshot.projects.iter().filter(shown) {
        let Some(project_id) = project
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let name = project
            .title
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or_else(|| {
                project
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or(project_id);
        project_names.insert(project_id, name);
    }
    let waiting = waiting_openers(snapshot);
    let mut rows: Vec<(&str, super::status::TrayRow<'_>)> = snapshot
        .sessions
        .iter()
        .filter_map(|session| {
            if session.lifecycle_state.as_deref().map(str::trim) == Some("stopped")
                || session.is_subworker == Some(true)
            {
                return None;
            }
            let project_id = session.project_id.as_deref().map(str::trim).unwrap_or("");
            // Match `rows_only_of_remote`: exclude sessions outside the active presentation projects.
            let project_name = *project_names.get(project_id)?;
            let session_id = session.session_id.as_deref().map(str::trim).unwrap_or("");
            let title = session
                .display_title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .or_else(|| {
                    session
                        .title
                        .as_deref()
                        .map(str::trim)
                        .filter(|title| !title.is_empty())
                })
                .unwrap_or("");
            let updated_at = session.updated_at.as_deref().map(str::trim).unwrap_or("");
            Some((
                updated_at,
                super::status::TrayRow {
                    project_id,
                    project_name,
                    session_id,
                    title,
                    activity: session.activity.as_deref().map(str::trim).unwrap_or(""),
                    attention_kind: session.attention.0.as_deref().map(str::trim).unwrap_or(""),
                    awaiting_approval: session.awaiting_approval.unwrap_or(false)
                        || waiting.contains(&session_id),
                    awaiting_answer: session.awaiting_answer.unwrap_or(false),
                    pending_question_count: session.pending_question_count.unwrap_or(0.0),
                },
            ))
        })
        .collect();
    // Match the legacy `listSessions` ordering (`ORDER BY updatedAt DESC, projectId ASC,
    // sessionId ASC`) before `group_rows` applies project/session caps so the same projects win
    // tray slots on both read paths while preserving Needs You / Working / Done inside each project.
    rows.sort_by(|(a_updated, a), (b_updated, b)| {
        b_updated
            .cmp(a_updated)
            .then_with(|| a.project_id.cmp(b.project_id))
            .then_with(|| a.session_id.cmp(b.session_id))
    });
    super::status::group_rows(rows.into_iter().map(|(_, row)| row), broadcast)
}
