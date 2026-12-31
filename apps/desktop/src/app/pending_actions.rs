//! The desktop's pending actions (`ghostex_gx_core::pending_actions`): what the user did that the
//! app showed as done at once, on its way to gxserver. Each action is kept in client storage
//! (`pendingActions`) from the moment it is queued until it landed or was dismissed, so an app
//! restart sends it again (a share link waits for a new press: `needs_a_new_click`); it is posted
//! off the app's thread, tried again on its own while gxserver is unreachable or busy, and shown in
//! the sidebar (native_sidebar/pending_actions.rs) while it is on its way or after it failed.
//!
//! CDXC:PendingActions 2026-12-28 DECISION:
//! User: "If I have 5 seconds' undo, I should see a toast for 5 seconds so I can undo what I just did on a live page or on something like this. Undo is very important to me." What a page's Send, Archive or Ask for changes hands over waits here as long as Unsend is set to (Settings > Chat) before its first try, under a toast with Undo, and nothing says "Sending" until then. Undo drops it and shows the page again with its picks, which it saved before it handed over. The page still closes on the press.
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
    PENDING_WAIT_COPY_GRACE_MS, PENDING_WAIT_QUIET_MS, PendingAction, PendingActionKind,
    PendingActionOutcome, PendingWait, page_action_kind, page_change_note,
    pending_action_call_outcome, pending_action_hold, pending_action_not_through,
    pending_action_outcome, pending_action_row, pending_action_try_timeout_ms,
    pending_action_undo_title, pending_action_wait_ms, without_pictures,
};
use gpui::{App, AsyncApp, Entity, Global, Task, WeakEntity};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::element::CefSurface;
use crate::app::gx_store::{
    PageAsk, RecordStore, gx_rpc, remove_record, scan_record_raw, write_record,
};
use crate::app::helpers::GpuiRemoteProjectReference;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::native_chat::state::NativeChatView;
use crate::app::native_sidebar::pending_actions::{PendingActionCommand, SidebarPendingActions};
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast, UndoClock,
};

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
    /// Where the reader sent it, for its Undo; `None` for one kept from before a restart.
    from: Option<PageSentFrom>,
}

/// Where a page was sent from: who shows its Undo, and where that shows the page again.
#[derive(Clone)]
pub(crate) enum PageSentFrom {
    /// A place that closed it, or still shows it as sent: a toast, whose Undo runs this.
    Page(Rc<dyn Fn(&mut App)>),
    /// Its card in a chat's Catch up, whose own notice has the Undo (gx-chat-core
    /// `inbox_catch_up/pages.rs`).
    CatchUp(WeakEntity<NativeChatView>),
    /// Catch up of the Inbox of every project, whose own notice has it too.
    InboxRun,
}

/// The toast's id: one at a time, for the page sent last.
const UNDO_TOAST_ID: &str = "page-undo";
/// How often a copy's Undo is told to gxserver again while it did not answer.
const UNDO_TOLD_AGAIN: Duration = Duration::from_secs(1);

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
    /// gxserver has it. `left_open`: some of the page's questions still wait for the reader.
    Settled {
        left_open: bool,
    },
    Failed(&'a str),
}

fn page_id_of(action: &PendingAction) -> Option<&str> {
    if !action.kind.is_page() {
        return None;
    }
    action
        .id
        .rsplit('\u{1f}')
        .next()
        .filter(|id| !id.is_empty())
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

/// The chat actions of the Live page submits and change requests in flight for `chat_machine_id`,
/// replayed into a newly started chat runtime so a reopened or refreshed chat never flashes an
/// already-submitted page.
pub(crate) fn in_flight_page_actions(chat_machine_id: &str, cx: &App) -> Vec<Value> {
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
        .filter_map(|queued| pending_chat_action(&queued.action, page_id_of(&queued.action)?, 0))
        .collect()
}

#[cfg(not(ghostex_web))]
fn action_closes_page(action: &PendingAction, page_id: &str, machine_id: Option<&str>) -> bool {
    // One that shows a failure and is still tried keeps its answers in the queue.
    if action.failure.is_some() && !action.still_tried {
        return false;
    }
    let closes = matches!(
        action.kind,
        PendingActionKind::PageSend
            | PendingActionKind::PageArchive
            | PendingActionKind::PageChange
            | PendingActionKind::PageDismiss
            | PendingActionKind::PageSnooze
    );
    if !closes {
        return false;
    }
    let Some(action_page_id) = action
        .id
        .rsplit('\u{1f}')
        .next()
        .filter(|id| !id.is_empty())
    else {
        return false;
    };
    let target_machine = machine_id.unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
    action_page_id.eq_ignore_ascii_case(page_id)
        && machine_matches(action.machine_id.as_deref(), target_machine)
}

/// Whether a Live page's answers or close action (Send, Archive, Ask for changes, Dismiss, Snooze)
/// are currently waiting in the in-memory pending actions queue (including during the Unsend
/// window or while a remote computer is offline).
#[cfg(not(ghostex_web))]
pub(crate) fn page_answers_wait(page_id: &str, machine_id: Option<&str>, cx: &App) -> bool {
    let Some(queue) = cx.try_global::<PendingActions>() else {
        return false;
    };
    queue
        .queued
        .iter()
        .any(|queued| action_closes_page(&queued.action, page_id, machine_id))
}

/// Same check against the persisted `pendingActions` store on disk, used during startup restore
/// before `attach()` finishes loading the queue asynchronously.
#[cfg(not(ghostex_web))]
pub(crate) fn page_answers_wait_on_disk(page_id: &str, machine_id: Option<&str>) -> bool {
    scan_record_raw(STORE, KEY_PREFIX, now_ms())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, raw)| serde_json::from_str::<PendingAction>(&raw).ok())
        .filter(|action| !action.needs_a_new_click())
        .any(|action| action_closes_page(&action, page_id, machine_id))
}

/// What an open chat hears when a page's action is queued. `undo_ms` is how long it can be taken
/// back, for the chat whose Catch up shows its Undo.
fn pending_chat_action(action: &PendingAction, page_id: &str, undo_ms: i64) -> Option<Value> {
    match action.kind {
        PendingActionKind::PageSend | PendingActionKind::PageArchive => Some(json!({
            "type": "pageSubmitPending",
            "pageId": page_id,
            "seenOnly": action.kind == PendingActionKind::PageArchive,
            "atMs": action.created_at_ms,
            "undoMs": undo_ms,
        })),
        PendingActionKind::PageChange => Some(json!({
            "type": "pageChangePending",
            "pageId": page_id,
            "title": action.subject,
            "note": page_change_note(&action.body),
            "atMs": action.created_at_ms,
            "undoMs": undo_ms,
        })),
        PendingActionKind::ShareLink
        | PendingActionKind::PageDismiss
        | PendingActionKind::PageSnooze => None,
    }
}

/// Queues a choice from a Live page's ⋯ menu: a call to the page's gxserver, `route` with `body`.
pub(crate) fn enqueue_page_menu_call(
    kind: PendingActionKind,
    page_id: &str,
    subject: String,
    machine_id: Option<String>,
    route: &str,
    body: &Value,
    cx: &mut App,
) {
    let machine = machine_id
        .as_deref()
        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
    // Snoozed after a Dismiss that failed, or the other way round: the last choice stands.
    let id = format!("pageMenu\u{1f}{machine}\u{1f}{page_id}");
    let action = PendingAction {
        id,
        kind,
        subject,
        machine_id,
        url: route.to_string(),
        body: body.to_string(),
        created_at_ms: now_ms(),
        attempts: 0,
        failure: None,
        still_tried: false,
        waits: None,
        draft: None,
    };
    let undo = action.clone();
    enqueue(action, cx);
    show_menu_undo(undo, cx);
}

/// Undo of a page's Dismiss or Snooze. Neither tells the agent anything, so they went at once.
fn show_menu_undo(action: PendingAction, cx: &mut App) {
    let title = match action.kind {
        PendingActionKind::PageDismiss => "Dismissed",
        PendingActionKind::PageSnooze => "Snoozed",
        _ => return,
    };
    let subject = action.subject.clone();
    let wait = crate::app::gx_chat::undo_wait_ms().max(PENDING_WAIT_QUIET_MS);
    let command = json!({ "undoPageMenu": action.id });
    let run = Rc::new(move |cx: &mut App| undo_menu_call(action.clone(), cx));
    let toast = undo_toast(title, subject, command, run, wait);
    cx.defer(move |cx| {
        if let Some(app) = first_app(cx) {
            app.update(cx, |app, cx| app.upsert_gpui_app_toast(toast, cx));
        }
    });
}

fn undo_menu_call(action: PendingAction, cx: &mut App) {
    /// How long the call that is taken back can still be on its way.
    const LANDS_WITHIN: Duration = Duration::from_secs(3);
    let Ok(mut body) = serde_json::from_str::<Value>(&action.body) else {
        return;
    };
    if action.kind == PendingActionKind::PageDismiss {
        body["kind"] = json!("questionRestore");
    } else {
        body = json!({
            "kind": "questionForLater",
            "questionId": body["questionId"],
            "later": false,
            "projectId": body["projectId"],
            "sessionId": body["sessionId"],
        });
    }
    let id = action.id;
    cx.spawn(async move |cx| {
        let began = std::time::Instant::now();
        while cx.update(|cx| queued_action(&id, cx).is_some_and(|action| action.failure.is_none()))
            && began.elapsed() < LANDS_WITHIN
        {
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        let remote = cx.update(|cx| {
            let queue = cx.global_mut::<PendingActions>();
            queue.queued.retain(|queued| queued.action.id != id);
            forget(id.clone(), cx);
            publish(cx);
            match action.machine_id.as_deref() {
                Some(machine) => remote_target(machine, cx).map(Some).ok_or(()),
                None => Ok(None),
            }
        });
        let undone = match remote {
            Ok(remote) => gx_rpc(remote, &action.url, body).await.is_ok(),
            Err(()) => false,
        };
        if !undone {
            cx.update(|cx| {
                if let Some(app) = first_app(cx) {
                    app.update(cx, |app, cx| {
                        app.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Could not undo",
                            "The page's computer can't be reached. Find the page in the Inbox under Snoozed or Recent.",
                            cx,
                        )
                    });
                }
            });
        }
    })
    .detach();
}

/// Whether a message from a page's bridge hands over what the reader sent: the page's answers
/// (`submit`) or a request for a change (`change`).
pub(crate) fn is_page_hand_off(message: &Value) -> bool {
    matches!(message["type"].as_str(), Some("submit" | "change"))
}

/// How old a hand-over may be when the app reads it. The page waits a little longer for the app's
/// word and then sends for itself (theme.rs `HAND_OFF_WAIT_MS`), so one read too late is left to it.
const HAND_OFF_MAX_AGE_MS: i64 = 3_000;

/// Whether the page still waits for the app to take `message`. One from a page that doesn't wait
/// (an older gxserver's) names no time.
pub(crate) fn is_hand_off_in_time(message: &Value) -> bool {
    message["at"]
        .as_i64()
        .is_none_or(|at| now_ms() - at <= HAND_OFF_MAX_AGE_MS)
}

/// Tells the page whether the app took what it handed over (`message`). A page that was not told
/// it is taken sends it itself, so what the app doesn't take is never lost.
pub(crate) fn answer_hand_off(
    surface: Option<&Entity<CefSurface>>,
    message: &Value,
    took: bool,
    cx: &mut App,
) {
    if !took {
        crate::support_logs::append_always(
            crate::support_logs::GpuiSupportLog::AppModal,
            "gpui.livePage.handOffNotTaken",
            json!({ "type": message["type"], "path": message["path"], "at": message["at"] }),
        );
    }
    let (Some(surface), Some(reply)) = (surface, message["reply"].as_str()) else {
        return;
    };
    let detail = json!({ "reply": reply, "took": took });
    surface.update(cx, |surface, _| {
        surface.execute_app_owned_script(&format!(
            "window.dispatchEvent(new CustomEvent('ghostexHostTook',{{detail:{detail}}}))"
        ))
    });
}

/// Queues a Live page's Send / Seen / Archive, or its request for a change, into the
/// pending actions queue and notifies every open chat view on that computer in the same turn.
/// `message` is the page's hand-off (`is_page_hand_off`) and `body` what it would post.
pub(crate) fn enqueue_live_page_hand_off(
    message: &Value,
    page_id: &str,
    page_url: &str,
    body: &str,
    subject: String,
    machine_id: Option<String>,
    from: PageSentFrom,
    cx: &mut App,
) {
    let page_id = page_id.trim();
    if page_id.is_empty() {
        return;
    }
    let machine = machine_id
        .as_deref()
        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
    let change = message["type"] == "change";
    let (id, kind, route) = if change {
        // Each request is an action of its own: a second one while the first is on its way is
        // another thing the user asked for, and only the same one twice is dropped.
        let change_id = message["changeId"].as_str().unwrap_or_default();
        let id = format!("change\u{1f}{machine}\u{1f}{change_id}\u{1f}{page_id}");
        (id, PendingActionKind::PageChange, "/request-changes")
    } else {
        let id = format!("page\u{1f}{machine}\u{1f}{page_id}");
        (id, page_action_kind(body), "/answers")
    };
    let address = page_url
        .split(['?', '#'])
        .next()
        .unwrap_or(page_url)
        .trim_end_matches('/');
    let url = format!("{}{route}", address.trim_end_matches("/answers"));
    if change {
        drop_failed_changes(page_id, machine_id.as_deref(), cx);
    }
    let wait = pending_action_wait_ms(kind, crate::app::gx_chat::undo_wait_ms());
    let waits = (wait > 0).then(|| PendingWait {
        until_ms: now_ms() + wait as i64,
        hold_id: uuid::Uuid::new_v4().to_string(),
    });
    let action = PendingAction {
        id: id.clone(),
        kind,
        subject,
        machine_id,
        url,
        body: body.to_string(),
        created_at_ms: now_ms(),
        attempts: 0,
        failure: None,
        still_tried: false,
        waits,
        draft: message["draft"].as_str().map(str::to_string),
    };
    enqueue_from(action, Some(from), cx);
    show_undo(cx);
}

/// The address of `action`'s page, and how its computer is reached: what opens it again.
fn page_of(action: &PendingAction) -> Option<(String, Option<GpuiRemoteProjectReference>)> {
    let (page, _) = action.url.rsplit_once('/')?;
    let remote = action.machine_id.clone();
    let remote = remote.map(|remote_machine_id| GpuiRemoteProjectReference {
        remote_machine_id,
        project_id: String::new(),
    });
    Some((page.to_string(), remote))
}

/// Whether the place `action` was sent from shows its Undo itself now.
fn has_own_notice(queued: &Queued, cx: &App) -> bool {
    match &queued.from {
        // Also once it is closed: its dock has a toast then.
        Some(PageSentFrom::CatchUp(chat)) => chat.upgrade().is_some(),
        Some(PageSentFrom::InboxRun) => {
            first_app(cx).is_some_and(|app| app.read(cx).gx_store.inbox.run_is_open())
        }
        Some(PageSentFrom::Page(_)) => false,
        None => true,
    }
}

/// Raises the toast with Undo for the page sent last that still waits, for as long as it does.
pub(crate) fn show_undo(cx: &mut App) {
    // Deferred: the app may be what is being updated right now.
    cx.defer(|cx| {
        let waiting = cx.try_global::<PendingActions>().and_then(|queue| {
            let waiting = |queued: &&Queued| {
                (queued.action.waits.as_ref()).is_some_and(|waits| waits.until_ms > now_ms())
            };
            (queue.queued.iter().rev())
                .filter(waiting)
                .find(|queued| !has_own_notice(queued, cx))
                .map(|queued| queued.action.clone())
        });
        let Some(app) = first_app(cx) else {
            return;
        };
        let Some((action, waits)) =
            waiting.and_then(|action| action.waits.clone().map(|waits| (action, waits)))
        else {
            app.update(cx, |app, cx| app.remove_gpui_app_toast(UNDO_TOAST_ID, cx));
            return;
        };
        let id = action.id.clone();
        let run: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| undo(&id, true, cx));
        let toast = undo_toast(
            pending_action_undo_title(action.kind),
            action.subject,
            json!({ "undoPageSend": waits.hold_id }),
            run,
            (waits.until_ms - now_ms()).max(0) as u64,
        );
        app.update(cx, |app, cx| app.upsert_gpui_app_toast(toast, cx));
    });
}

pub(crate) fn undo_toast(
    title: &str,
    subject: String,
    command: Value,
    run: Rc<dyn Fn(&mut App)>,
    duration_ms: u64,
) -> GpuiAppToast {
    GpuiAppToast {
        id: UNDO_TOAST_ID.to_string(),
        level: GpuiAppToastLevel::Success,
        title: title.to_string(),
        description: Some(subject).filter(|subject| !subject.is_empty()),
        copy_text: None,
        action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
            chat: WeakEntity::new_invalid(),
            command,
            label: None,
            clock: UndoClock::on_time(),
            run: Some(run),
        }))),
        loading: false,
        persistent: false,
        duration_ms,
        epoch: 0,
    }
}

/// The time the Undo of what `page_id` sent has.
pub(crate) fn undo_clock(page_id: &str, cx: &App) -> Option<UndoClock> {
    let queue = cx.try_global::<PendingActions>()?;
    let (action, waits) = (queue.queued.iter().rev())
        .filter(|queued| {
            page_id_of(&queued.action).is_some_and(|id| id.eq_ignore_ascii_case(page_id))
        })
        .find_map(|queued| Some((&queued.action, queued.action.waits.as_ref()?)))?;
    let wait = pending_action_wait_ms(action.kind, crate::app::gx_chat::undo_wait_ms());
    let left = (waits.until_ms - now_ms()).max(0) as u64;
    let millis = std::time::Duration::from_millis;
    Some(UndoClock::running(millis(wait), millis(left)))
}

/// Undo on what `page_id` sent (on `machine_id`, when that is known), from Catch up's own notice. `reopen`
/// opens the page on its own.
pub(crate) fn undo_page(page_id: &str, machine_id: Option<&str>, reopen: bool, cx: &mut App) {
    let id = cx.try_global::<PendingActions>().and_then(|queue| {
        (queue.queued.iter().rev())
            .map(|queued| &queued.action)
            .find(|action| {
                action.waits.is_some()
                    && page_id_of(action).is_some_and(|id| id.eq_ignore_ascii_case(page_id))
                    && machine_id.is_none_or(|id| machine_matches(action.machine_id.as_deref(), id))
            })
            .map(|action| action.id.clone())
    });
    match id {
        Some(id) => undo(&id, reopen, cx),
        None => too_late(cx),
    }
}

fn too_late(cx: &mut App) {
    if let Some(app) = first_app(cx) {
        app.update(cx, |app, cx| {
            app.dispatch_gpui_app_modal_toast(
                "warning",
                "Too late to undo",
                "Your answer was already sent.",
                cx,
            )
        });
    }
}

/// Takes back the waiting action `id`: it never goes out, and its page waits on the reader again.
fn undo(id: &str, reopen: bool, cx: &mut App) {
    let queue = cx.global_mut::<PendingActions>();
    let waits = |queued: &Queued| queued.action.id == id && queued.action.waits.is_some();
    let Some(at) = queue.queued.iter().position(waits) else {
        too_late(cx);
        return;
    };
    let Queued { action, from, .. } = queue.queued.remove(at);
    forget(id.to_string(), cx);
    if action.kind == PendingActionKind::PageChange
        && let Some(page_id) = page_id_of(&action)
    {
        crate::app::page_change_box::note_undone(page_id, page_change_note(&action.body), cx);
    }
    notify_chats_for_page_action(&action, PageActionPhase::Failed(""), cx);
    let show = reopen.then(|| match from {
        Some(PageSentFrom::Page(show)) => show,
        _ => open_page(&action),
    });
    drop_copy(action, show, cx);
    publish(cx);
    show_undo(cx);
}

/// Opens the page of `action` where Settings > Chat > Open Live pages in says.
fn open_page(action: &PendingAction) -> Rc<dyn Fn(&mut App)> {
    let page = page_of(action);
    Rc::new(move |cx| {
        if let (Some((url, remote)), Some(app)) = (page.clone(), first_app(cx)) {
            app.update(cx, |app, cx| app.open_linked_visual_page(url, remote, cx));
        }
    })
}

/// Has the page's gxserver keep a copy of what waits (`pending_action_hold`). One that can't, an
/// older Ghostex on another computer, leaves it to this app, which keeps it on disk.
fn keep_copy(action: &PendingAction, cx: &mut App) {
    let Some((hold, _)) = pending_action_hold(action, now_ms()) else {
        return;
    };
    let Ok(url) = hold_address(action, cx) else {
        return;
    };
    cx.background_executor()
        .spawn(async move { post_as_page(&url, &hold.to_string(), Duration::from_secs(10)) })
        .detach();
}

/// Where the copy of `action` is kept, on its computer's current port.
fn hold_address(action: &PendingAction, cx: &mut App) -> Result<String, String> {
    let (_, url) = pending_action_hold(action, 0).unwrap_or_default();
    address_now(
        &PendingAction {
            url,
            ..action.clone()
        },
        cx,
    )
}

/// Tells gxserver to drop its copy, again and again until it answers or the copy's time is over.
/// One that says it went out is told to the reader: the page is answered. `show` shows the page
/// again: at once, or for a change request once gxserver has its words for the page's box.
fn drop_copy(action: PendingAction, show: Option<Rc<dyn Fn(&mut App)>>, cx: &mut App) {
    /// How long the page waits for that.
    const WORDS: Duration = Duration::from_millis(1_500);
    let Some(waits) = action.waits.clone() else {
        return;
    };
    let mut cancel = json!({ "op": "cancel", "holdId": waits.hold_id });
    let mut show = show;
    if action.kind == PendingActionKind::PageChange {
        cancel["note"] = json!(page_change_note(&action.body));
    } else if let Some(show) = show.take() {
        cx.defer(move |cx| show(cx));
    }
    let cancel = cancel.to_string();
    cx.spawn(async move |cx| {
        while now_ms() < waits.until_ms + PENDING_WAIT_COPY_GRACE_MS {
            let url = cx.update(|cx| hold_address(&action, cx));
            if let Ok(url) = url {
                let body = cancel.clone();
                let timeout = if show.is_some() {
                    WORDS
                } else {
                    Duration::from_secs(5)
                };
                let posting = (cx.background_executor())
                    .spawn(async move { post_as_page(&url, &body, timeout) });
                let (status, answer) = posting.await;
                if let Some(show) = show.take() {
                    cx.update(|cx| show(cx));
                }
                if status.is_some() {
                    if answer["sent"] == true {
                        cx.update(|cx| {
                            // Cards left open by an earlier Send do not keep a page that is changed now.
                            let settled = PageActionPhase::Settled {
                                left_open: action.kind != PendingActionKind::PageChange
                                    && answer["leftOpen"] == true,
                            };
                            notify_chats_for_page_action(&action, settled, cx);
                            too_late(cx);
                        });
                    }
                    return;
                }
            }
            if let Some(show) = show.take() {
                cx.update(|cx| show(cx));
            }
            cx.background_executor().timer(UNDO_TOLD_AGAIN).await;
        }
    })
    .detach();
}

/// A new request for a page takes the place of one that failed, whose row and words go.
fn drop_failed_changes(page_id: &str, machine_id: Option<&str>, cx: &mut App) {
    let queue = cx.default_global::<PendingActions>();
    let failed: Vec<String> = queue
        .queued
        .iter()
        .map(|queued| &queued.action)
        .filter(|action| {
            action.kind == PendingActionKind::PageChange
                && action.failure.is_some()
                && action.machine_id.as_deref() == machine_id
                && page_id_of(action) == Some(page_id)
        })
        .map(|action| action.id.clone())
        .collect();
    queue
        .queued
        .retain(|queued| !failed.contains(&queued.action.id));
    for id in failed {
        forget(id, cx);
    }
}

pub(crate) fn tell_inbox_page_asked(page_id: &str, ask: PageAsk, cx: &mut App) {
    let apps = cx
        .try_global::<PendingActions>()
        .map(|queue| queue.apps.clone())
        .unwrap_or_default();
    let page_id = page_id.to_string();
    // Deferred, as `publish` is: the app may be what is being updated right now.
    cx.defer(move |cx| {
        for app in apps.iter().filter_map(WeakEntity::upgrade) {
            app.update(cx, |app, cx| {
                app.gx_store_inbox_page_asked(&page_id, ask, cx)
            });
        }
    });
}

/// Tells the Inbox and the open chats of a page's computer that a change to it was asked for, before the request
/// itself can go (its files are still on their way, app/page_change_box.rs), or, with `asked` off,
/// that it will not go after all.
pub(crate) fn page_change_asked(
    page_id: &str,
    machine_id: Option<&str>,
    title: &str,
    asked: bool,
    cx: &mut App,
) {
    let ask = if asked {
        PageAsk::OnItsWay
    } else {
        PageAsk::NotSent
    };
    tell_inbox_page_asked(page_id, ask, cx);
    let chats: Vec<Entity<NativeChatView>> = cx
        .try_global::<PendingActions>()
        .map(|queue| {
            queue
                .chats
                .iter()
                .filter_map(WeakEntity::upgrade)
                .filter(|chat| machine_matches(machine_id, &chat.read(cx).config.machine_id))
                .collect()
        })
        .unwrap_or_default();
    for chat in chats {
        let payload = if asked {
            json!({ "type": "pageChangePending", "pageId": page_id, "title": title, "note": "" })
        } else {
            json!({ "type": "pageChangeFailed", "pageId": page_id, "error": "" })
        };
        chat.update(cx, |chat, cx| chat.invoke(payload, cx));
    }
}

fn notify_chats_for_page_action(action: &PendingAction, phase: PageActionPhase<'_>, cx: &mut App) {
    let Some(page_id) = page_id_of(action) else {
        return;
    };
    // Another request for the same page is still on its way: the page goes on showing that one.
    if action.kind == PendingActionKind::PageChange
        && !matches!(phase, PageActionPhase::Pending)
        && cx.try_global::<PendingActions>().is_some_and(|queue| {
            queue.queued.iter().any(|queued| {
                queued.action.id != action.id
                    && queued.action.kind == PendingActionKind::PageChange
                    && queued.action.failure.is_none()
                    && queued.action.machine_id == action.machine_id
                    && page_id_of(&queued.action) == Some(page_id)
            })
        })
    {
        return;
    }
    let ask = match phase {
        PageActionPhase::Pending
            if action.waits.is_some()
                && matches!(queued_from(&action.id, cx), Some(PageSentFrom::InboxRun)) =>
        {
            PageAsk::Waits
        }
        PageActionPhase::Pending => PageAsk::OnItsWay,
        // Some of its questions still wait for the reader, so it stays in the Inbox with those.
        PageActionPhase::Settled { left_open: true } => PageAsk::NotSent,
        PageActionPhase::Settled { left_open: false } => PageAsk::Taken,
        PageActionPhase::Failed(_) => PageAsk::NotSent,
    };
    tell_inbox_page_asked(page_id, ask, cx);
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
    let change = action.kind == PendingActionKind::PageChange;
    // Only the chat whose Catch up it was sent from shows its Undo.
    let undo_in = queued_from(&action.id, cx).and_then(|from| match from {
        PageSentFrom::CatchUp(chat) => chat.upgrade(),
        _ => None,
    });
    let left = (action.waits.as_ref()).map_or(0, |waits| waits.until_ms - now_ms());
    for chat in chats {
        let payload = match phase {
            PageActionPhase::Pending => {
                let undo_ms = if undo_in.as_ref() == Some(&chat) {
                    left
                } else {
                    0
                };
                pending_chat_action(action, page_id, undo_ms).unwrap_or_default()
            }
            PageActionPhase::Settled { .. } if change => {
                json!({ "type": "pageChangeSettled", "pageId": page_id })
            }
            PageActionPhase::Settled { left_open } => json!({
                "type": "pageSubmitSettled",
                "pageId": page_id,
                "seenOnly": seen_only,
                "leftOpen": left_open,
            }),
            PageActionPhase::Failed(err) => {
                let report_error = if toast_target == Some(chat.entity_id()) {
                    err
                } else {
                    ""
                };
                json!({
                    "type": if change { "pageChangeFailed" } else { "pageSubmitFailed" },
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
            .partition::<Vec<_>, _>(PendingAction::needs_a_new_click)
    });
    cx.spawn(async move |cx| {
        let (left, kept) = read.await;
        cx.update(|cx| drop_unfinished(left, cx));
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
                    notify_pending.push(action.clone());
                }
                if action.failure.is_none() || action.still_tried {
                    start.push(action.id.clone());
                }
                queue.queued.push(Queued {
                    action,
                    sending: None,
                    from: None,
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

/// Drops kept actions that wait for a new press, and says so for a share link. One the user
/// pressed again meanwhile keeps its own copy.
fn drop_unfinished(mut left: Vec<PendingAction>, cx: &mut App) {
    left.retain(|action| queued_action(&action.id, cx).is_none());
    // One that had failed already said so then.
    let link = (left.iter())
        .any(|action| action.kind == PendingActionKind::ShareLink && action.failure.is_none());
    left.into_iter().for_each(|action| forget(action.id, cx));
    let Some(app) = first_app(cx).filter(|_| link) else {
        return;
    };
    app.update(cx, |app, cx| {
        app.dispatch_gpui_app_modal_toast(
            "warning",
            "A share link may be missing",
            "Ghostex closed while it was being created. Open Share link on that page to check.",
            cx,
        )
    });
}

/// Queues `action`, replacing a failed one with the same id, and starts sending it. Returns at
/// once: any open chat hides the page in the same turn, and the disk write runs concurrently
/// with the post so storage never stalls delivery.
pub(crate) fn enqueue(action: PendingAction, cx: &mut App) {
    enqueue_from(action, None, cx);
}

fn enqueue_from(action: PendingAction, from: Option<PageSentFrom>, cx: &mut App) {
    let queue = cx.default_global::<PendingActions>();
    let id = action.id.clone();
    // Deduplicate double-clicks / double-hotkeys while an identical action is already in flight.
    // Other answers for the same page are the reader's newer ones and take its place.
    if queue.queued.iter().any(|queued| {
        queued.action.id == id
            && queued.action.failure.is_none()
            && queued.action.body == action.body
    }) {
        return;
    }
    queue.queued.retain(|queued| queued.action.id != id);
    let snapshot = action.clone();
    queue.queued.push(Queued {
        action,
        sending: None,
        from,
    });
    keep_copy(&snapshot, cx);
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
                queued.action.still_tried = false;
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

fn queued_from(id: &str, cx: &App) -> Option<PageSentFrom> {
    (cx.try_global::<PendingActions>()?.queued.iter())
        .find(|queued| queued.action.id == id)
        .and_then(|queued| queued.from.clone())
}

/// Whether the action is being sent now, and has not failed.
pub(crate) fn is_on_its_way(id: &str, cx: &App) -> bool {
    queued_action(id, cx).is_some_and(|action| action.failure.is_none())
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
    let Ok(mut raw) = serde_json::to_string(action) else {
        return;
    };
    // Counted as client storage does, twice over. The words are kept whatever the draft and the
    // pictures weigh.
    let too_large = |raw: &str| raw.len() as i64 * 2 > STORE.max_entry_bytes;
    let mut action = action.clone();
    if too_large(&raw)
        && action.draft.take().is_some()
        && let Ok(words) = serde_json::to_string(&action)
    {
        raw = words;
    }
    if too_large(&raw)
        && let Some(words) =
            without_pictures(&action).and_then(|action| serde_json::to_string(&action).ok())
    {
        raw = words;
    }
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

/// Posts the action until it landed, failed for good, or ran out of tries, once its Undo is over.
async fn try_until_settled(id: String, cx: &mut AsyncApp) {
    if let Some(waits) = cx.update(|cx| queued_action(&id, cx)?.waits) {
        let left = (waits.until_ms - now_ms()).max(0) as u64;
        cx.background_executor()
            .timer(Duration::from_millis(left))
            .await;
        cx.update(|cx| {
            let queue = cx.global_mut::<PendingActions>();
            for queued in queue
                .queued
                .iter_mut()
                .filter(|queued| queued.action.id == id)
            {
                queued.action.waits = None;
            }
            let sent_from_run = matches!(queued_from(&id, cx), Some(PageSentFrom::InboxRun));
            if let Some(action) = queued_action(&id, cx).filter(|_| sent_from_run)
                && let Some(page_id) = page_id_of(&action)
            {
                tell_inbox_page_asked(page_id, PageAsk::OnItsWay, cx);
            }
            publish(cx);
        });
    }
    loop {
        let Some((action, address)) = cx.update(|cx| {
            let action = queued_action(&id, cx)?;
            let address = address_now(&action, cx);
            Some((action, address))
        }) else {
            return;
        };
        let mut left_open = false;
        let outcome = match address {
            Err(reason) => PendingActionOutcome::TryAgain(reason),
            Ok(_) if action.kind.is_gxserver_call() => call(&action, cx).await,
            Ok(url) => {
                let body = action.body.clone();
                let timeout = Duration::from_millis(pending_action_try_timeout_ms(&action));
                let (status, answer) = cx
                    .background_executor()
                    .spawn(async move { post_as_page(&url, &body, timeout) })
                    .await;
                left_open = answer["leftOpen"] == true;
                // A page whose answer was taken back was sent again as it was: its agent was told
                // nothing.
                if answer["unchanged"] == true {
                    cx.update(|cx| tell_nothing_changed(&action, cx));
                }
                pending_action_outcome(action.kind, status, answer["error"].as_str())
            }
        };
        let wait = cx.update(|cx| settle(&id, outcome, left_open, cx));
        let Some(wait) = wait else {
            return;
        };
        cx.background_executor().timer(wait).await;
    }
}

/// Applies one try's outcome; the wait before the next try, or `None` when the tries are over.
fn settle(
    id: &str,
    outcome: PendingActionOutcome,
    left_open: bool,
    cx: &mut App,
) -> Option<Duration> {
    let queue = cx.global_mut::<PendingActions>();
    let index = queue
        .queued
        .iter()
        .position(|queued| queued.action.id == id)?;
    let shown = queue.queued[index].action.failure.clone();
    let (failed, wait) = match outcome {
        PendingActionOutcome::Done => {
            let done_action = queue.queued.remove(index).action;
            let settled = PageActionPhase::Settled { left_open };
            notify_chats_for_page_action(&done_action, settled, cx);
            forget(id.to_string(), cx);
            publish(cx);
            return None;
        }
        PendingActionOutcome::TryAgain(reason) => {
            let action = &mut queue.queued[index].action;
            let wait = pending_action_not_through(action, reason).map(Duration::from_millis);
            match action
                .failure
                .clone()
                .filter(|failed| shown.as_ref() != Some(failed))
            {
                Some(failed) => (failed, wait),
                // Nothing new to say: it is not shown as failed yet, or for this very reason.
                None => return wait,
            }
        }
        PendingActionOutcome::Failed(reason) => {
            let action = &mut queue.queued[index].action;
            action.attempts += 1;
            action.still_tried = false;
            action.failure = Some(reason.clone());
            (reason, None)
        }
    };
    let action = queue.queued[index].action.clone();
    // One still tried says so once, also when the reason changes (busy, then not reached).
    if shown.is_none() || wait.is_none() {
        notify_chats_for_page_action(&action, PageActionPhase::Failed(&failed), cx);
    }
    if wait.is_none() {
        bring_page_back(&action, &failed, cx);
    }
    if action.kind == PendingActionKind::ShareLink {
        crate::app::window::share_link_popover::share_link_failed(&action.id, &failed, cx);
    }
    let generation = next_persist_generation(&action.id);
    cx.spawn(async move |cx| keep(&action, generation, cx).await)
        .detach();
    publish(cx);
    wait
}

/// A page whose answers were refused for good comes back where it was sent from, with every pick
/// and word still in it, and says why; Send sends it again. Catch up and the Inbox show its card
/// again themselves (`PageActionPhase::Failed`).
fn bring_page_back(action: &PendingAction, reason: &str, cx: &mut App) {
    let Some(PageSentFrom::Page(open)) = queued_from(&action.id, cx) else {
        return;
    };
    if action.kind != PendingActionKind::PageSend {
        return;
    }
    let draft = action.draft.clone().and_then(|draft| {
        let (page, _) = action.url.rsplit_once('/')?;
        let url = format!("{page}/draft");
        let address = address_now(
            &PendingAction {
                url,
                ..action.clone()
            },
            cx,
        )
        .ok()?;
        Some((address, draft))
    });
    let said = format!("Not sent. {reason}");
    let page_id = page_id_of(action).unwrap_or_default().to_string();
    cx.spawn(async move |cx| {
        if let Some((address, draft)) = draft {
            cx.background_executor()
                .spawn(async move { post_as_page(&address, &draft, Duration::from_secs(10)) })
                .await;
        }
        cx.update(|cx| {
            open(cx);
            if let Some(app) = first_app(cx) {
                app.update(cx, |app, cx| app.say_on_open_page(page_id, said, cx));
            }
        });
    })
    .detach();
}

/// The remote computer's current tunnel to its gxserver, asked of any window that knows it.
pub(crate) fn remote_target(
    machine_id: &str,
    cx: &mut App,
) -> Option<GpuiRemoteGxserverRequestTarget> {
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
    let url = url::Url::parse(&action.url).map_err(|_| not_connected(machine_id))?;
    target
        .page_address(url)
        .ok_or_else(|| not_connected(machine_id))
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
        PendingActionKind::PageSend
        | PendingActionKind::PageArchive
        | PendingActionKind::PageChange
        | PendingActionKind::PageDismiss
        | PendingActionKind::PageSnooze => {}
    }
}

/// The first workspace window's app still open, for a notice about an action.
pub(crate) fn first_app(cx: &App) -> Option<Entity<GhostexGpuiApp>> {
    cx.try_global::<PendingActions>()?
        .apps
        .iter()
        .find_map(WeakEntity::upgrade)
}

/// Posts `body` to `url` as the page itself does (plain text): the status, `None` when gxserver
/// was not reached, and its answer.
fn post_as_page(url: &str, body: &str, timeout: Duration) -> (Option<u16>, Value) {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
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
        return (None, Value::Null);
    };
    let status = response.status().as_u16();
    let answer = response
        .body_mut()
        .read_to_string()
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_default();
    (Some(status), answer)
}

fn tell_nothing_changed(action: &PendingAction, cx: &mut App) {
    let (Some(app), Some(page_id)) = (first_app(cx), page_id_of(action)) else {
        return;
    };
    app.update(cx, |app, cx| {
        app.page_answers_unchanged(page_id, &action.subject, cx)
    });
}

/// Hands the sidebar the rows as they are now and redraws every window's sidebar.
fn publish(cx: &mut App) {
    let Some(queue) = cx.try_global::<PendingActions>() else {
        return;
    };
    let rows = queue
        .queued
        .iter()
        // One that waits has its Undo, and no row until it is on its way.
        .filter(|queued| queued.action.waits.is_none())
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

#[cfg(all(test, not(ghostex_web)))]
mod tests {
    use super::*;

    fn sample_action(
        id: &str,
        kind: PendingActionKind,
        machine_id: Option<&str>,
        failure: Option<&str>,
    ) -> PendingAction {
        PendingAction {
            id: id.to_string(),
            kind,
            subject: "Review".to_string(),
            machine_id: machine_id.map(str::to_string),
            url: "http://127.0.0.1:58744/visual/abc/answers".to_string(),
            body: "{}".to_string(),
            created_at_ms: 1,
            attempts: 0,
            failure: failure.map(str::to_string),
            waits: None,
            still_tried: false,
            draft: None,
        }
    }

    #[test]
    fn action_closes_page_matches_pending_page_actions_and_ignores_others() {
        let send_local = sample_action(
            "page\u{1f}local\u{1f}0123abcd",
            PendingActionKind::PageSend,
            None,
            None,
        );
        assert!(action_closes_page(&send_local, "0123ABCD", None));
        assert!(action_closes_page(&send_local, "0123abcd", Some("local")));
        assert!(!action_closes_page(&send_local, "0123abcd", Some("mac16")));
        assert!(!action_closes_page(&send_local, "deadbeef", None));

        let dismiss_remote = sample_action(
            "pageMenu\u{1f}mac16\u{1f}0123abcd",
            PendingActionKind::PageDismiss,
            Some("mac16"),
            None,
        );
        assert!(action_closes_page(
            &dismiss_remote,
            "0123abcd",
            Some("mac16")
        ));
        assert!(!action_closes_page(&dismiss_remote, "0123abcd", None));

        let failed = sample_action(
            "page\u{1f}local\u{1f}0123abcd",
            PendingActionKind::PageSend,
            None,
            Some("offline"),
        );
        assert!(!action_closes_page(&failed, "0123abcd", None));

        let share = sample_action(
            "share\u{1f}local\u{1f}0123abcd",
            PendingActionKind::ShareLink,
            None,
            None,
        );
        assert!(!action_closes_page(&share, "0123abcd", None));
    }
}
