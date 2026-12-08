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

use std::rc::Rc;
use std::time::Duration;

use ghostex_gx_core::pending_actions::{
    PENDING_ACTION_AUTO_ATTEMPTS, PENDING_ACTION_TRY_TIMEOUT_MS, PendingAction, PendingActionKind,
    PendingActionOutcome, pending_action_call_outcome, pending_action_outcome,
    pending_action_retry_delay_ms, pending_action_row,
};
use gpui::{App, AsyncApp, Entity, Global, Task, WeakEntity};
use serde_json::Value;

use crate::GhostexGpuiApp;
use crate::app::gx_store::{RecordStore, gx_rpc, remove_record, scan_record_raw, write_record};
use crate::app::model::GpuiRemoteGxserverRequestTarget;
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
}

impl Global for PendingActions {}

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
                }
                queue.queued.push(Queued {
                    action,
                    sending: None,
                });
            }
            for id in start {
                send(id, false, cx);
            }
            publish(cx);
        });
    })
    .detach();
}

/// Queues `action`, replacing a queued one with the same id, and starts sending it. Returns at
/// once: the action is kept on disk and posted afterwards.
pub(crate) fn enqueue(action: PendingAction, cx: &mut App) {
    let queue = cx.default_global::<PendingActions>();
    let id = action.id.clone();
    queue.queued.retain(|queued| queued.action.id != id);
    queue.queued.push(Queued {
        action,
        sending: None,
    });
    send(id, true, cx);
    publish(cx);
}

/// A row's Retry or Dismiss.
fn run_command(command: PendingActionCommand, cx: &mut App) {
    match command {
        PendingActionCommand::Retry(id) => {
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
            send(id, true, cx);
        }
        PendingActionCommand::Dismiss(id) => {
            cx.global_mut::<PendingActions>()
                .queued
                .retain(|queued| queued.action.id != id);
            forget(id, cx);
        }
    }
    publish(cx);
}

/// Starts (or restarts) the tries of the queued action `id`; `write` keeps it on disk first.
fn send(id: String, write: bool, cx: &mut App) {
    let task = cx.spawn({
        let id = id.clone();
        async move |cx| {
            if write {
                let action = cx.update(|cx| queued_action(&id, cx));
                if let Some(action) = action {
                    keep(&action, cx).await;
                }
            }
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

/// Writes the action to client storage, off the app's thread.
async fn keep(action: &PendingAction, cx: &mut AsyncApp) {
    let Ok(raw) = serde_json::to_string(action) else {
        return;
    };
    let stored = key(&action.id);
    cx.background_executor()
        .spawn(async move {
            let _ = write_record(STORE, &stored, &raw, now_ms());
        })
        .await;
    // Landed or dismissed while it was being written: the copy goes too.
    let id = action.id.clone();
    cx.update(|cx| {
        if queued_action(&id, cx).is_none() {
            forget(id, cx);
        }
    });
}

fn forget(id: String, cx: &mut App) {
    cx.background_executor()
        .spawn(async move {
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
            queue.queued.remove(index);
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
    action.failure = Some(failed);
    let action = action.clone();
    cx.spawn(async move |cx| keep(&action, cx).await).detach();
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
