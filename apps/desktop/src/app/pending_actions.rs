//! The desktop's pending actions (`ghostex_gx_core::pending_actions`): what the user did that the
//! app showed as done at once, on its way to gxserver. Each action is kept in client storage
//! (`pendingActions`) from the moment it is queued until it landed or was dismissed, so an app
//! restart sends it again; it is posted off the app's thread, tried again on its own while gxserver
//! is unreachable or busy, and shown in the sidebar (native_sidebar/pending_actions.rs) while it is
//! on its way or after it failed.
//!
//! CDXC:PendingActions 2026-12-07 WHY:
//! One queue for the whole app, whichever window queued the action: the rows show in every
//! workspace window's sidebar, and a remote computer's tunnel port is asked of any window that
//! knows the computer, since it changes with every connection. Nothing here runs on a click's
//! path except putting the action in memory: the disk write and every post run afterwards.
//! SEE-ALSO: packages/gx-core/src/pending_actions.rs (the rules and the words),
//! apps/desktop/src/app/window/visual_page_modal/page_submit.rs (Live page Send and Archive),
//! packages/client-storage/catalog.ts (`pendingActions`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use ghostex_gx_core::pending_actions::{
    PENDING_ACTION_AUTO_ATTEMPTS, PENDING_ACTION_TRY_TIMEOUT_MS, PendingAction, PendingActionKind,
    PendingActionOutcome, page_action_kind, pending_action_call_outcome, pending_action_outcome,
    pending_action_retry_delay_ms, pending_action_row,
};
use gpui::{App, AsyncApp, Entity, Global, Task, WeakEntity};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::{RecordStore, gx_rpc, remove_record, scan_record_raw, write_record};
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::native_chat::state::NativeChatView;
use crate::app::native_sidebar::pending_actions::{PendingActionCommand, SidebarPendingActions};

const MIB: i64 = 1024 * 1024;

/// `protectedDisk`: the user's own answers, never evicted for room. An entry has room for the
/// largest answers gxserver takes (1 MiB, counted twice over as UTF-16); one left for 30 days is let
/// go.
const STORE: RecordStore = RecordStore {
    id: "pendingActions",
    version: 1,
    max_entry_bytes: 4 * MIB,
    max_bytes: 32 * MIB,
    max_entries: 200,
    max_age_ms: Some(30 * 24 * 60 * 60 * 1000),
};
const KEY_PREFIX: &str = "ghostex.pendingActions.";

struct Queued {
    action: PendingAction,
    /// The task trying to send it; dropping it stops the tries.
    sending: Option<Task<()>>,
}

#[derive(Default)]
struct PendingActions {
    queued: Vec<Queued>,
    /// Every workspace window's app, redrawn when a row changes.
    apps: Vec<WeakEntity<GhostexGpuiApp>>,
    /// Every open native chat view, notified synchronously when a Live page submit starts,
    /// settles, or fails so the Inbox, Work panel, Catch up and counts update in the same frame.
    chats: Vec<WeakEntity<NativeChatView>>,
}

impl Global for PendingActions {}

enum PageActionPhase<'a> {
    Pending,
    Settled,
    Failed(&'a str),
}

fn page_id_of(action: &PendingAction) -> Option<&str> {
    match action.kind {
        PendingActionKind::PageSend | PendingActionKind::PageArchive => action
            .id
            .rsplit('\u{1f}')
            .next()
            .filter(|id| !id.is_empty()),
        PendingActionKind::ShareLink => None,
    }
}

fn machine_matches(action_machine_id: Option<&str>, chat_machine_id: &str) -> bool {
    match action_machine_id {
        None => chat_machine_id.is_empty() || chat_machine_id == ghostex_gx_core::LOCAL_MACHINE_ID,
        Some(id) => chat_machine_id == id,
    }
}

/// Registers an open `NativeChatView` so pending Live page submits notify it synchronously.
pub(crate) fn register_chat_view(chat: WeakEntity<NativeChatView>, cx: &mut App) {
    let queue = cx.default_global::<PendingActions>();
    queue.chats.retain(|existing| existing.upgrade().is_some());
    if !queue.chats.iter().any(|existing| existing == &chat) {
        queue.chats.push(chat);
    }
}

/// Currently in-flight Live page submits for `chat_machine_id`, replayed into a newly started
/// chat runtime so a reopened or refreshed chat never flashes an already-submitted page.
pub(crate) fn in_flight_page_submits(chat_machine_id: &str, cx: &App) -> Vec<(String, bool, i64)> {
    let Some(queue) = cx.try_global::<PendingActions>() else {
        return Vec::new();
    };
    queue
        .queued
        .iter()
        .filter(|queued| {
            queued.action.failure.is_none()
                && machine_matches(queued.action.machine_id.as_deref(), chat_machine_id)
        })
        .filter_map(|queued| {
            let page_id = page_id_of(&queued.action)?.to_string();
            let seen_only = queued.action.kind == PendingActionKind::PageArchive;
            Some((page_id, seen_only, queued.action.created_at_ms))
        })
        .collect()
}

/// Queues a Live page's Send / Skip all / Seen / Archive into the pending actions queue and
/// notifies every open chat view on that computer in the same turn.
pub(crate) fn enqueue_live_page_submit(
    page_id: &str,
    page_url: &str,
    body: &str,
    subject: String,
    machine_id: Option<String>,
    cx: &mut App,
) {
    let page_id = page_id.trim();
    if page_id.is_empty() {
        return;
    }
    let address = page_url
        .split(['?', '#'])
        .next()
        .unwrap_or(page_url)
        .trim_end_matches('/');
    let url = if address.ends_with("/answers") {
        address.to_string()
    } else {
        format!("{address}/answers")
    };
    let action = PendingAction {
        id: format!(
            "page\u{1f}{}\u{1f}{page_id}",
            machine_id
                .as_deref()
                .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID)
        ),
        kind: page_action_kind(body),
        subject,
        machine_id,
        url,
        body: body.to_string(),
        created_at_ms: now_ms(),
        attempts: 0,
        failure: None,
    };
    enqueue(action, cx);
}

fn notify_chats_for_page_action(action: &PendingAction, phase: PageActionPhase<'_>, cx: &mut App) {
    let Some(page_id) = page_id_of(action) else {
        return;
    };
    let seen_only = action.kind == PendingActionKind::PageArchive;
    let chats: Vec<Entity<NativeChatView>> = cx
        .try_global::<PendingActions>()
        .map(|queue| {
            queue
                .chats
                .iter()
                .filter_map(WeakEntity::upgrade)
                .filter(|chat| {
                    machine_matches(
                        action.machine_id.as_deref(),
                        &chat.read(cx).config.machine_id,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if chats.is_empty() {
        return;
    }
    let toast_target = match phase {
        PageActionPhase::Failed(err) if !err.is_empty() => chats
            .iter()
            .find(|chat| chat.read(cx).mentions_page(page_id))
            .or_else(|| chats.first())
            .map(Entity::entity_id),
        _ => None,
    };
    for chat in chats {
        let payload = match phase {
            PageActionPhase::Pending => json!({
                "type": "pageSubmitPending",
                "pageId": page_id,
                "seenOnly": seen_only,
                "atMs": action.created_at_ms,
            }),
            PageActionPhase::Settled => json!({
                "type": "pageSubmitSettled",
                "pageId": page_id,
                "seenOnly": seen_only,
            }),
            PageActionPhase::Failed(err) => {
                let report_error = if toast_target == Some(chat.entity_id()) {
                    err
                } else {
                    ""
                };
                json!({
                    "type": "pageSubmitFailed",
                    "pageId": page_id,
                    "error": report_error,
                })
            }
        };
        chat.update(cx, |chat, cx| chat.invoke(payload, cx));
    }
}

/// Waits briefly for visible chat views behind a floating Live page modal to apply the optimistic
/// removal (`pageSubmitPending`) and present one main-window frame before the modal unmaps, so
/// closing the modal never exposes a stale Inbox row while CEF tears down. Bounded so a parked or
/// minimized main window never stalls closing.
pub(crate) async fn wait_for_page_hidden_and_painted(
    page_id: String,
    machine_id: Option<String>,
    cx: &mut AsyncApp,
) {
    let any_showing = |cx: &mut App| -> bool {
        cx.try_global::<PendingActions>().is_some_and(|queue| {
            queue
                .chats
                .iter()
                .filter_map(WeakEntity::upgrade)
                .filter(|chat| {
                    machine_matches(machine_id.as_deref(), &chat.read(cx).config.machine_id)
                })
                .any(|chat| chat.read(cx).shows_waiting_page_in_inbox(&page_id))
        })
    };
    if !cx.update(any_showing) {
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_millis(180);
    while std::time::Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(4))
            .await;
        if !cx.update(any_showing) {
            break;
        }
    }
    let Some(main_window) =
        cx.update(|cx| crate::app::helpers::window_glass::main_window_handle(cx))
    else {
        return;
    };
    let (tx, rx) = futures::channel::oneshot::channel::<()>();
    let scheduled = main_window
        .update(cx, |_, window, _| {
            window.refresh();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |_, _| {
                    let _ = tx.send(());
                });
            });
        })
        .is_ok();
    if !scheduled {
        return;
    }
    let timeout = cx.background_executor().timer(Duration::from_millis(350));
    futures::pin_mut!(rx, timeout);
    let _ = futures::future::select(rx, timeout).await;
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn key(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
}

/// Adds a workspace window's app to the queue's redraws; the first one starts the queue, which
/// reads the actions kept from before and sends those still on their way.
pub(crate) fn attach(app: WeakEntity<GhostexGpuiApp>, cx: &mut App) {
    let first = !cx.has_global::<PendingActions>();
    let queue = cx.default_global::<PendingActions>();
    queue.apps.retain(|app| app.upgrade().is_some());
    queue.apps.push(app);
    if !first {
        publish(cx);
        return;
    }
    let read = cx.background_executor().spawn(async move {
        scan_record_raw(STORE, KEY_PREFIX, now_ms())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, raw)| serde_json::from_str::<PendingAction>(&raw).ok())
            .collect::<Vec<_>>()
    });
    cx.spawn(async move |cx| {
        let kept = read.await;
        cx.update(|cx| {
            let mut start = Vec::new();
            let mut notify_pending = Vec::new();
            let queue = cx.global_mut::<PendingActions>();
            for action in kept {
                // An action queued since the read began is newer than its copy on disk.
                if queue
                    .queued
                    .iter()
                    .any(|queued| queued.action.id == action.id)
                {
                    continue;
                }
                if action.failure.is_none() {
                    start.push(action.id.clone());
                    notify_pending.push(action.clone());
                }
                queue.queued.push(Queued {
                    action,
                    sending: None,
                });
            }
            for action in &notify_pending {
                notify_chats_for_page_action(action, PageActionPhase::Pending, cx);
            }
            for id in start {
                send(id, false, cx);
            }
            publish(cx);
        });
    })
    .detach();
}

/// Queues `action`, replacing a failed one with the same id, and starts sending it. Returns at
/// once: any open chat hides the page in the same turn, and the disk write runs concurrently
/// with the post so storage never stalls delivery.
pub(crate) fn enqueue(action: PendingAction, cx: &mut App) {
    let queue = cx.default_global::<PendingActions>();
    let id = action.id.clone();
    // Deduplicate double-clicks / double-hotkeys while an identical action is already in flight.
    if queue
        .queued
        .iter()
        .any(|queued| queued.action.id == id && queued.action.failure.is_none())
    {
        return;
    }
    queue.queued.retain(|queued| queued.action.id != id);
    let snapshot = action.clone();
    queue.queued.push(Queued {
        action,
        sending: None,
    });
    notify_chats_for_page_action(&snapshot, PageActionPhase::Pending, cx);
    send(id, true, cx);
    publish(cx);
}

/// A row's Retry or Dismiss.
fn run_command(command: PendingActionCommand, cx: &mut App) {
    match command {
        PendingActionCommand::Retry(id) => {
            let Some(snapshot) = ({
                let Some(queued) = cx
                    .global_mut::<PendingActions>()
                    .queued
                    .iter_mut()
                    .find(|queued| queued.action.id == id)
                else {
                    return;
                };
                queued.action.failure = None;
                queued.action.attempts = 0;
                Some(queued.action.clone())
            }) else {
                return;
            };
            notify_chats_for_page_action(&snapshot, PageActionPhase::Pending, cx);
            send(id, true, cx);
        }
        PendingActionCommand::Dismiss(id) => {
            let removed = {
                let queue = cx.global_mut::<PendingActions>();
                let pos = queue
                    .queued
                    .iter()
                    .position(|queued| queued.action.id == id);
                pos.map(|idx| queue.queued.remove(idx).action)
            };
            forget(id, cx);
            if let Some(action) = removed {
                notify_chats_for_page_action(&action, PageActionPhase::Failed(""), cx);
            }
        }
    }
    publish(cx);
}

/// Monotonic per-action storage write generation, locked around `write_record` / `remove_record`
/// on background threads so an earlier detached `keep()` can never overwrite a later failure
/// snapshot or `forget()` deletion.
fn persist_generations() -> &'static Mutex<HashMap<String, u64>> {
    static GENERATIONS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    GENERATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_persist_generation(id: &str) -> u64 {
    let mut map = persist_generations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = map.get(id).copied().unwrap_or(0).wrapping_add(1).max(1);
    map.insert(id.to_string(), next);
    next
}

/// Starts (or restarts) the tries of the queued action `id`; `write` persists it concurrently so
/// SQLite I/O never delays the network request.
fn send(id: String, write: bool, cx: &mut App) {
    if write && let Some(action) = queued_action(&id, cx) {
        let generation = next_persist_generation(&id);
        cx.spawn(async move |cx| keep(&action, generation, cx).await)
            .detach();
    }
    let task = cx.spawn({
        let id = id.clone();
        async move |cx| {
            try_until_settled(id, cx).await;
        }
    });
    if let Some(queued) = cx
        .global_mut::<PendingActions>()
        .queued
        .iter_mut()
        .find(|queued| queued.action.id == id)
    {
        queued.sending = Some(task);
    }
}

fn queued_action(id: &str, cx: &App) -> Option<PendingAction> {
    cx.try_global::<PendingActions>()?
        .queued
        .iter()
        .find(|queued| queued.action.id == id)
        .map(|queued| queued.action.clone())
}

/// Writes the action to client storage, off the app's thread, skipping if a newer snapshot or
/// `forget()` has already superseded `generation`.
async fn keep(action: &PendingAction, generation: u64, cx: &mut AsyncApp) {
    let Ok(raw) = serde_json::to_string(action) else {
        return;
    };
    let id = action.id.clone();
    let stored = key(&id);
    cx.background_executor()
        .spawn(async move {
            let map = persist_generations()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if map.get(&id).copied().unwrap_or(0) != generation {
                return;
            }
            let _ = write_record(STORE, &stored, &raw, now_ms());
        })
        .await;
}

fn forget(id: String, cx: &mut App) {
    let generation = next_persist_generation(&id);
    cx.background_executor()
        .spawn(async move {
            let map = persist_generations()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if map.get(&id).copied().unwrap_or(0) != generation {
                return;
            }
            let _ = remove_record(&key(&id));
        })
        .detach();
}

/// Posts the action until it landed, failed for good, or ran out of tries.
async fn try_until_settled(id: String, cx: &mut AsyncApp) {
    loop {
        let Some((action, address)) = cx.update(|cx| {
            let action = queued_action(&id, cx)?;
            let address = address_now(&action, cx);
            Some((action, address))
        }) else {
            return;
        };
        let outcome = match address {
            Err(reason) => PendingActionOutcome::TryAgain(reason),
            Ok(_) if action.kind.is_gxserver_call() => call(&action, cx).await,
            Ok(url) => {
                let body = action.body.clone();
                let (status, error) = cx
                    .background_executor()
                    .spawn(async move { post(&url, &body) })
                    .await;
                pending_action_outcome(action.kind, status, error.as_deref())
            }
        };
        let wait = cx.update(|cx| settle(&id, outcome, cx));
        let Some(wait) = wait else {
            return;
        };
        cx.background_executor().timer(wait).await;
    }
}

/// Applies one try's outcome; the wait before the next try, or `None` when the tries are over.
fn settle(id: &str, outcome: PendingActionOutcome, cx: &mut App) -> Option<Duration> {
    let queue = cx.global_mut::<PendingActions>();
    let index = queue
        .queued
        .iter()
        .position(|queued| queued.action.id == id)?;
    let failed = match outcome {
        PendingActionOutcome::Done => {
            let done_action = queue.queued.remove(index).action;
            notify_chats_for_page_action(&done_action, PageActionPhase::Settled, cx);
            forget(id.to_string(), cx);
            publish(cx);
            return None;
        }
        PendingActionOutcome::TryAgain(reason) => {
            let action = &mut queue.queued[index].action;
            action.attempts += 1;
            if action.attempts < PENDING_ACTION_AUTO_ATTEMPTS {
                return Some(Duration::from_millis(pending_action_retry_delay_ms(
                    action.attempts,
                )));
            }
            reason
        }
        PendingActionOutcome::Failed(reason) => {
            queue.queued[index].action.attempts += 1;
            reason
        }
    };
    let action = &mut queue.queued[index].action;
    action.failure = Some(failed.clone());
    let action = action.clone();
    notify_chats_for_page_action(&action, PageActionPhase::Failed(&failed), cx);
    let generation = next_persist_generation(&action.id);
    cx.spawn(async move |cx| keep(&action, generation, cx).await)
        .detach();
    publish(cx);
    None
}

/// The remote computer's current tunnel to its gxserver, asked of any window that knows it.
fn remote_target(machine_id: &str, cx: &mut App) -> Option<GpuiRemoteGxserverRequestTarget> {
    let apps = cx
        .try_global::<PendingActions>()
        .map(|queue| queue.apps.clone())
        .unwrap_or_default();
    apps.iter()
        .filter_map(WeakEntity::upgrade)
        .find_map(|app| app.read(cx).gpui_remote_gxserver_request_target(machine_id))
}

fn not_connected(machine_id: &str) -> String {
    let name = crate::app::helpers::gpui_remote_machine_name_from_settings(machine_id)
        .unwrap_or_else(|| "The other computer".to_string());
    format!("{name} is not connected.")
}

/// Where the action goes now: its address as queued, on the remote computer's current tunnel port
/// for a remote one. A gxserver call keeps its route; only its computer must be connected.
fn address_now(action: &PendingAction, cx: &mut App) -> Result<String, String> {
    let Some(machine_id) = action.machine_id.as_deref() else {
        return Ok(action.url.clone());
    };
    let target = remote_target(machine_id, cx).ok_or_else(|| not_connected(machine_id))?;
    if action.kind.is_gxserver_call() {
        return Ok(action.url.clone());
    }
    let mut url = url::Url::parse(&action.url).map_err(|_| not_connected(machine_id))?;
    url.set_port(Some(target.local_port))
        .map_err(|_| not_connected(machine_id))?;
    Ok(url.to_string())
}

/// Sends a gxserver call action (`url` is its route, `body` its params) to its computer's gxserver
/// and, once it landed, does what its kind does with the answer.
async fn call(action: &PendingAction, cx: &mut AsyncApp) -> PendingActionOutcome {
    let remote = match action.machine_id.as_deref() {
        None => None,
        Some(machine_id) => match cx.update(|cx| remote_target(machine_id, cx)) {
            Some(target) => Some(target),
            None => return PendingActionOutcome::TryAgain(not_connected(machine_id)),
        },
    };
    let params = serde_json::from_str::<Value>(&action.body).unwrap_or(Value::Null);
    let result = gx_rpc(remote, &action.url, params).await;
    let outcome = pending_action_call_outcome(
        action.kind,
        result
            .as_ref()
            .map(|_| ())
            .map_err(|error| (error.unanswered, error.message.as_str())),
    );
    if let (PendingActionOutcome::Done, Ok(reply)) = (&outcome, result) {
        let action = action.clone();
        cx.update(|cx| landed(&action, &reply, cx));
    }
    outcome
}

/// What a landed gxserver call does with gxserver's answer.
fn landed(action: &PendingAction, reply: &Value, cx: &mut App) {
    match action.kind {
        PendingActionKind::ShareLink => {
            crate::app::window::share_link_popover::share_link_created(action, reply, cx);
        }
        PendingActionKind::PageSend | PendingActionKind::PageArchive => {}
    }
}

/// The first workspace window's app still open, for a notice about an action.
pub(crate) fn first_app(cx: &App) -> Option<Entity<GhostexGpuiApp>> {
    cx.try_global::<PendingActions>()?
        .apps
        .iter()
        .find_map(WeakEntity::upgrade)
}

/// Posts `body` to `url` as the page itself does (plain text); the status, `None` when gxserver
/// was not reached, and the answer's `error` text.
fn post(url: &str, body: &str) -> (Option<u16>, Option<String>) {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(PENDING_ACTION_TRY_TIMEOUT_MS)))
        .http_status_as_error(false)
        .proxy(None)
        .build();
    let agent = ghostex_gx_client::loopback_safe_agent(config);
    let Ok(mut response) = agent
        .post(url)
        .header("Content-Type", "text/plain;charset=UTF-8")
        .header("X-Ghostex-Answer-Sender", "desktop")
        .header("X-Ghostex-Answer-Surface", "visual_page_window")
        .send(body)
    else {
        return (None, None);
    };
    let status = response.status().as_u16();
    let error = response
        .body_mut()
        .read_to_string()
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|answer| answer["error"].as_str().map(str::to_string));
    (Some(status), error)
}

/// Hands the sidebar the rows as they are now and redraws every window's sidebar.
fn publish(cx: &mut App) {
    let Some(queue) = cx.try_global::<PendingActions>() else {
        return;
    };
    let rows = queue
        .queued
        .iter()
        .map(|queued| pending_action_row(&queued.action))
        .collect();
    let apps = queue.apps.clone();
    cx.set_global(SidebarPendingActions {
        rows,
        command: Rc::new(run_command),
    });
    cx.defer(move |cx| {
        for app in apps.iter().filter_map(WeakEntity::upgrade) {
            app.update(cx, |_, cx| cx.notify());
        }
    });
}
