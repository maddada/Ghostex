//! Reopens the Live page or Inbox card the reader had open and in front when Ghostex closed or
//! updated, at the same scroll position and with answers already typed or picked.
//!
//! CDXC:Updates 2026-12-30 DECISION (Q3647, GitHub #3258):
//! User approved reopening the Live page or Inbox card they were reading after a restart or an
//! update, at the same spot (scroll place, answers already typed or picked). Only what was open
//! and in front when the app ended is reopened; hidden/minimized page pills are not reopened, and
//! nothing pops up if the page or card was closed, answered, withdrawn, or retired meanwhile.
//! Answers and scroll for Live pages already live on gxserver (`/visual/<id>/draft`,
//! `/visual/<id>/scroll`, plus offline `kept_draft.rs`), and this module flushes both at quit
//! (`visual_page_quit.rs`), saves the frontmost reading surface in client storage, validates on
//! startup that it is still open, and reopens it once. Never persists secret-request values.
//! SEE-ALSO: packages/client-storage/catalog.ts (`reopenOpenReading`),
//! apps/desktop/src/app/visual_page_quit.rs,
//! apps/desktop/src/app/window/visual_page_modal/page_script.js (`__ghostexPageScroll.flush`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ghostex_gx_core::InboxRunKind;
use gpui::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::{
    InboxWrite, RecordRead, RecordStore, gx_rpc, read_record_raw, remove_record, write_record,
};
use crate::app::helpers::gpui_local_gxserver_api_port;
use crate::app::model::app_modal_kind::GpuiAppModalKind;
use crate::app::native_chat::minimized_pages::PageOwnerChat;
use crate::app::native_docs::published_page::{DocsPageSource, DocsPendingPage};
use crate::app::native_inbox::PendingInboxRunUiRestore;
use crate::app::visual_page_modal_lifecycle::ResolvedVisualPageUrl;
use crate::app::window::visual_page_modal::{GpuiVisualPageModalWindow, page_id};

const KIB: i64 = 1024;
const REOPEN_STORE: RecordStore = RecordStore {
    id: "reopenOpenReading",
    version: 1,
    max_entry_bytes: 256 * KIB,
    max_bytes: 256 * KIB,
    max_entries: 4,
    max_age_ms: Some(7 * 24 * 60 * 60 * 1000),
};
const REOPEN_KEY: &str = "ghostex.reopenOpenReading";

/// How long after startup we wait for local/remote gxserver or Inbox lists to arrive before giving
/// up on restoring what was open before the restart.
const RESTORE_WAIT_LIMIT: Duration = Duration::from_secs(20);
/// Poll interval while waiting for a remote machine tunnel or local gxserver to come up.
const RESTORE_POLL_INTERVAL: Duration = Duration::from_millis(300);

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// The single reading surface that was open and in front when Ghostex closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum SavedReading {
    /// Floating Live page popup, Gx Air beside-the-chat page, or published Live page in Files.
    VisualPage {
        page_id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_machine_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_project_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner_machine_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner_project_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner_session_id: Option<String>,
        #[serde(default)]
        beside: bool,
        #[serde(default)]
        in_files: bool,
    },
    /// Open Inbox card / Catch up item or floating Inbox notice card (`native_inbox`).
    InboxRunItem {
        item_key: String,
        run_kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        machine_id: Option<String>,
        #[serde(default)]
        floats: bool,
        #[serde(default)]
        for_agents: bool,
        #[serde(default)]
        wants_full: bool,
        #[serde(default)]
        scroll_y: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_write: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_text: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tick_labels: Vec<String>,
    },
    /// Floating Inbox card opened from a chat's Inbox dock (`native_chat/dock_ask_modal.rs`).
    ChatDockCard {
        machine_id: String,
        project_id: String,
        session_id: String,
        row_key: String,
        #[serde(default)]
        for_agents: bool,
        #[serde(default)]
        scroll_y: f32,
    },
}

/// Pending one-shot restore held on the lead `GhostexGpuiApp` while startup loads Inbox / chats.
pub(crate) struct PendingReadingRestore {
    pub(crate) reading: SavedReading,
    pub(crate) deadline: Instant,
    /// True while an async check (`page_answers_wait_on_disk` + `/api/readVisualPageSource`) is
    /// still confirming that an Inbox Live page was not answered, retired, or withdrawn while
    /// Ghostex was closed.
    pub(crate) awaiting_page_check: bool,
}

/// Checks persisted pending answers and asks the owning gxserver whether `page_id` is still open
/// (unanswered, unretired, not withdrawn, and still present) before reopening it on startup.
async fn wait_for_open_visual_page(
    this: &gpui::WeakEntity<GhostexGpuiApp>,
    cx: &mut gpui::AsyncApp,
    page_id: String,
    remote_machine_id: Option<String>,
    deadline: Instant,
) -> bool {
    let disk_check_id = page_id.clone();
    let disk_check_machine = remote_machine_id.clone();
    let waiting_on_disk = cx
        .background_executor()
        .spawn(async move {
            crate::app::pending_actions::page_answers_wait_on_disk(
                &disk_check_id,
                disk_check_machine.as_deref(),
            )
        })
        .await;
    if waiting_on_disk {
        return false;
    }

    // Wait until the owning gxserver (local or remote tunnel) answers within `deadline`,
    // refreshing the remote tunnel target on every attempt in case its port changed.
    loop {
        if Instant::now() >= deadline {
            return false;
        }
        let Ok(still_wanted) = this.read_with(cx, |app, _| {
            app.pending_open_reading_restore.is_some()
                && app.native_app_modal_kind().is_none()
                && app.inbox_run().is_none()
        }) else {
            return false;
        };
        if !still_wanted {
            return false;
        }
        let remote_target = if let Some(machine_id) = remote_machine_id.as_deref() {
            let target = this
                .read_with(cx, |app, _| {
                    app.gpui_remote_gxserver_request_target(machine_id)
                })
                .ok()
                .flatten();
            let Some(target) = target else {
                cx.background_executor().timer(RESTORE_POLL_INTERVAL).await;
                continue;
            };
            Some(target)
        } else {
            None
        };
        match gx_rpc(
            remote_target,
            "/api/readVisualPageSource",
            json!({ "pageId": page_id }),
        )
        .await
        {
            Ok(status) => return visual_page_is_still_open(&status),
            Err(_) if Instant::now() < deadline => {
                cx.background_executor().timer(RESTORE_POLL_INTERVAL).await;
            }
            Err(_) => return false,
        }
    }
}

fn inbox_write_to_str(write: InboxWrite) -> &'static str {
    match write {
        InboxWrite::Reply => "reply",
        InboxWrite::Ticks => "ticks",
        InboxWrite::Comment => "comment",
        InboxWrite::Change => "change",
    }
}

fn inbox_write_from_str(word: &str) -> Option<InboxWrite> {
    match word {
        "reply" => Some(InboxWrite::Reply),
        "ticks" => Some(InboxWrite::Ticks),
        "comment" => Some(InboxWrite::Comment),
        "change" => Some(InboxWrite::Change),
        _ => None,
    }
}

fn run_kind_to_str(kind: InboxRunKind) -> &'static str {
    match kind {
        InboxRunKind::Main => "main",
        InboxRunKind::Finished => "finished",
    }
}

fn run_kind_from_str(word: &str) -> InboxRunKind {
    match word {
        "finished" => InboxRunKind::Finished,
        _ => InboxRunKind::Main,
    }
}

/// Decides from `/api/readVisualPageSource`'s response whether a Live page is still open and
/// unanswered (so it should reopen after a restart). Returns `false` if the page was deleted,
/// retired/superseded, answered, or withdrawn while Ghostex was closed.
pub(crate) fn visual_page_is_still_open(status: &Value) -> bool {
    if status.get("exists").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    if status.get("retired").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if status.get("answered").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if status.get("withdrawnByUser").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    // Older gxservers (e.g. 15.0.2/14.3.0) omit `exists` and still emit `"questionsLeft": false`
    // and `"createdAtMs": null` for missing pages; require actual non-null record metadata.
    if status.get("exists").is_none() {
        return status.get("createdAtMs").and_then(Value::as_i64).is_some()
            || status.get("projectId").and_then(Value::as_str).is_some()
            || status.get("refreshable").and_then(Value::as_bool) == Some(true);
    }
    true
}

/// Ensures that during multi-window quit, a sibling window with nothing open cannot overwrite a
/// window that already saved an open Live page or Inbox card.
static SAVED_ON_QUIT: AtomicBool = AtomicBool::new(false);

fn save_record(reading: Option<&SavedReading>, during_quit: bool) {
    match reading {
        Some(reading) => {
            if during_quit {
                SAVED_ON_QUIT.store(true, Ordering::Release);
            }
            if let Ok(raw) = serde_json::to_string(reading) {
                let _ = write_record(REOPEN_STORE, REOPEN_KEY, &raw, now_ms());
            }
        }
        None => {
            if !during_quit || !SAVED_ON_QUIT.load(Ordering::Acquire) {
                let _ = remove_record(REOPEN_KEY);
            }
        }
    }
}

/// Reads and immediately removes any saved reading snapshot so it is strictly one-shot.
fn take_saved_record() -> Option<SavedReading> {
    let raw = match read_record_raw(REOPEN_STORE, REOPEN_KEY, now_ms()) {
        Ok(RecordRead::Payload(raw)) => Some(raw),
        _ => None,
    };
    let _ = remove_record(REOPEN_KEY);
    raw.and_then(|raw| serde_json::from_str::<SavedReading>(&raw).ok())
}

fn visual_page_snapshot(view: &GpuiVisualPageModalWindow, beside: bool) -> Option<SavedReading> {
    if view.is_hidden() {
        return None;
    }
    let id = view
        .page_id()
        .map(str::to_string)
        .or_else(|| page_id(view.url()))?;
    let owner = view.owner_chat();
    let remote_machine_id = view.remote_machine_id().map(str::to_string);
    let remote_project_id = owner
        .filter(|owner| remote_machine_id.as_deref() == Some(owner.machine_id.as_str()))
        .map(|owner| owner.project_id.clone());
    Some(SavedReading::VisualPage {
        page_id: id,
        title: view.display_title().to_string(),
        remote_machine_id,
        remote_project_id,
        owner_machine_id: owner.map(|owner| owner.machine_id.clone()),
        owner_project_id: owner.map(|owner| owner.project_id.clone()),
        owner_session_id: owner.map(|owner| owner.session_id.clone()),
        beside,
        in_files: false,
    })
}

fn visual_page_answers_wait(reading: &SavedReading, cx: &gpui::App) -> bool {
    match reading {
        SavedReading::VisualPage {
            page_id,
            remote_machine_id,
            ..
        } => crate::app::pending_actions::page_answers_wait(
            page_id,
            remote_machine_id.as_deref(),
            cx,
        ),
        _ => false,
    }
}

impl GhostexGpuiApp {
    /// Captures the single Live page or Inbox card currently open and in front, if any.
    pub(crate) fn capture_open_reading(&self, cx: &gpui::App) -> Option<SavedReading> {
        // 1. Floating Live page popup window (shown, never hidden pills).
        if let Some(modal) = self
            .native_app_modal
            .as_ref()
            .filter(|modal| modal.kind == GpuiAppModalKind::VisualPage)
            .and_then(|modal| {
                modal
                    .view
                    .clone()
                    .downcast::<GpuiVisualPageModalWindow>()
                    .ok()
            })
        {
            if let Some(reading) = visual_page_snapshot(modal.read(cx), false) {
                return (!visual_page_answers_wait(&reading, cx)).then_some(reading);
            }
        }

        // 2. Gx Air beside-the-chat Live page (shown).
        if let Some(beside) = self.gx_air_page_shown(cx) {
            if let Some(reading) = visual_page_snapshot(beside.read(cx), true) {
                return (!visual_page_answers_wait(&reading, cx)).then_some(reading);
            }
        }

        // 3. Open Inbox card / Catch up item (only while Inbox page is currently in front).
        if self.inbox_showing()
            && let Some(inbox) = self
                .islands_inbox()
                .cloned()
                .or_else(|| self.inbox_takeover.clone())
            && let Some(run) = self.inbox_run()
            && run.phase == ghostex_gx_core::InboxRunPhase::Item
            && let Some(step) = run.step()
        {
            let step_page_id = step.entry.row["page"]["pageId"]
                .as_str()
                .or_else(|| step.entry.row["pageId"].as_str())
                .filter(|id| !id.is_empty())
                .map(str::to_string);
            let step_machine_id = step
                .entry
                .project
                .split_once(':')
                .map(|(machine, _)| machine)
                .filter(|machine| !machine.is_empty() && *machine != "local")
                .map(str::to_string);
            if step.entry.gone
                || step.entry.is_leaving()
                || step
                    .entry
                    .mark
                    .is_some_and(ghostex_gx_core::InboxMark::settles)
                || self
                    .gx_store
                    .inbox
                    .item_is_settling(&step.id.0, step_page_id.as_deref())
                || step_page_id.as_deref().is_some_and(|pid| {
                    crate::app::pending_actions::page_answers_wait(
                        pid,
                        step_machine_id.as_deref(),
                        cx,
                    )
                })
            {
                return None;
            }
            let floats = self.inbox_run_floats();
            let ui = inbox.read(cx).open_run_ui_snapshot(&run, floats, cx);
            let for_agents = self.inbox_run_for_agents(&step.id.0);
            return Some(SavedReading::InboxRunItem {
                item_key: step.id.0,
                run_kind: run_kind_to_str(run.kind).to_string(),
                within: run.within().map(str::to_string),
                page_id: step_page_id,
                machine_id: step_machine_id,
                floats,
                for_agents,
                wants_full: ui.wants_full,
                scroll_y: ui.scroll_y,
                reply_write: ui.reply_write.map(|w| inbox_write_to_str(w).to_string()),
                reply_text: ui.reply_text,
                tick_labels: ui.tick_labels,
            });
        }

        // 4. Floating Inbox card opened from a chat's Inbox dock.
        for chat in self.native_chat_views.values() {
            let chat_ref = chat.read(cx);
            if let Some((row_key, for_agents, scroll_y)) = chat_ref.open_dock_modal_snapshot() {
                if let Some(owner) = PageOwnerChat::of_chat(&chat_ref.config) {
                    return Some(SavedReading::ChatDockCard {
                        machine_id: owner.machine_id,
                        project_id: owner.project_id,
                        session_id: owner.session_id,
                        row_key,
                        for_agents,
                        scroll_y,
                    });
                }
            }
        }

        // 5. Published Live page currently open and visible in front in Files view.
        if self.files_view_is_in_front()
            && let Some(source) = self.native_docs_active_page()
            && self.native_docs.page_surface.is_some()
            && let Some(id) = page_id(&source.url)
        {
            let remote_machine_id = source
                .remote_project
                .as_ref()
                .map(|r| r.remote_machine_id.clone());
            if crate::app::pending_actions::page_answers_wait(&id, remote_machine_id.as_deref(), cx)
            {
                return None;
            }
            let title = self
                .native_docs
                .active_document()
                .map(|doc| doc.name.to_string())
                .unwrap_or_default();
            return Some(SavedReading::VisualPage {
                page_id: id,
                title,
                remote_machine_id,
                remote_project_id: source.remote_project.as_ref().map(|r| r.project_id.clone()),
                owner_machine_id: None,
                owner_project_id: None,
                owner_session_id: None,
                beside: false,
                in_files: true,
            });
        }

        None
    }

    fn files_view_is_in_front(&self) -> bool {
        if self.islands_on() {
            !self.inbox_showing() && self.files_pane_on_screen()
        } else {
            self.takeover_page_on().is_none()
                && self.active_mode == crate::app::model::TitlebarMode::Manage
                && self
                    .project_editor_shell
                    .is_mode_awake(crate::app::model::TitlebarMode::Manage)
        }
    }

    /// Synchronously persists the currently open & in-front reading surface at app quit (or
    /// clears any previous record if no window has one open in front).
    pub(crate) fn save_open_reading_for_restart(&self, cx: &gpui::App) {
        let reading = self.capture_open_reading(cx);
        save_record(reading.as_ref(), true);
    }

    /// Cancels any pending startup restore because the user explicitly opened or closed a reading
    /// surface themselves.
    pub(crate) fn cancel_pending_open_reading_restore(&mut self) {
        self.pending_open_reading_restore = None;
        self.pending_inbox_run_ui_restore = None;
    }

    /// Starts one-shot restoration of whatever Live page or Inbox card was open and in front when
    /// Ghostex last quit (called once on startup by the lead window).
    pub(crate) fn start_reopen_open_reading(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = take_saved_record() else {
            return;
        };
        let deadline = Instant::now() + RESTORE_WAIT_LIMIT;
        match reading {
            SavedReading::VisualPage { .. } => {
                self.pending_open_reading_restore = Some(PendingReadingRestore {
                    reading: reading.clone(),
                    deadline,
                    awaiting_page_check: false,
                });
                self.spawn_visual_page_restore(reading, deadline, cx);
            }
            SavedReading::InboxRunItem {
                ref page_id,
                ref machine_id,
                ..
            } => {
                if let Some(pid) = page_id.clone() {
                    // Confirm on gxserver (and in persisted pending actions) that this Inbox Live
                    // page is still unanswered, unretired, and present before letting Catch up
                    // reopen it — even if `/api/inboxList` still includes it during answer delivery.
                    let machine = machine_id.clone();
                    self.pending_open_reading_restore = Some(PendingReadingRestore {
                        reading,
                        deadline,
                        awaiting_page_check: true,
                    });
                    cx.spawn(async move |this, cx| {
                        let open =
                            wait_for_open_visual_page(&this, cx, pid, machine, deadline).await;
                        let _ = this.update(cx, |app, cx| {
                            if !open {
                                app.cancel_pending_open_reading_restore();
                                return;
                            }
                            if let Some(pending) = app.pending_open_reading_restore.as_mut() {
                                pending.awaiting_page_check = false;
                            }
                            app.try_restore_open_inbox_reading(cx);
                        });
                    })
                    .detach();
                } else {
                    self.pending_open_reading_restore = Some(PendingReadingRestore {
                        reading,
                        deadline,
                        awaiting_page_check: false,
                    });
                    self.try_restore_open_inbox_reading(cx);
                }
            }
            SavedReading::ChatDockCard { .. } => {
                self.pending_open_reading_restore = Some(PendingReadingRestore {
                    reading,
                    deadline,
                    awaiting_page_check: false,
                });
            }
        }
    }

    /// Validates that a saved Live page still exists and is unanswered/unretired on its gxserver,
    /// then reopens it in its popup, beside the chat, or in Files view.
    fn spawn_visual_page_restore(
        &mut self,
        reading: SavedReading,
        deadline: Instant,
        cx: &mut Context<Self>,
    ) {
        let SavedReading::VisualPage {
            page_id: id,
            title,
            remote_machine_id,
            remote_project_id,
            owner_machine_id,
            owner_project_id,
            owner_session_id,
            beside,
            in_files,
        } = reading
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let open = wait_for_open_visual_page(
                &this,
                cx,
                id.clone(),
                remote_machine_id.clone(),
                deadline,
            )
            .await;
            if !open {
                let _ = this.update(cx, |app, _| app.cancel_pending_open_reading_restore());
                return;
            }

            let _ = this.update(cx, |app, cx| {
                // Never hijack if the user already opened another modal, page, or Inbox card,
                // or if answers for this page are waiting in `pending_actions`.
                if app.pending_open_reading_restore.take().is_none()
                    || app.native_app_modal_kind().is_some()
                    || app.gx_air_page_shown(cx).is_some()
                    || app.inbox_run().is_some()
                    || crate::app::pending_actions::page_answers_wait(
                        &id,
                        remote_machine_id.as_deref(),
                        cx,
                    )
                {
                    return;
                }
                let (url, remote_project) = if let Some(machine_id) = remote_machine_id.as_deref() {
                    let canonical = format!("http://127.0.0.1:1/visual/{id}");
                    match app.resolve_machine_visual_page_url(
                        machine_id,
                        remote_project_id.as_deref().unwrap_or_default(),
                        &canonical,
                    ) {
                        ResolvedVisualPageUrl::Ready {
                            url,
                            remote_project,
                            ..
                        } => (url, remote_project),
                        _ => return,
                    }
                } else {
                    let port = gpui_local_gxserver_api_port();
                    (format!("http://127.0.0.1:{port}/visual/{id}"), None)
                };

                if in_files && !app.gx_air_on() {
                    app.native_docs_open_page(
                        DocsPendingPage {
                            source: DocsPageSource {
                                url,
                                remote_project,
                            },
                            title,
                            origin: None,
                        },
                        cx,
                    );
                    return;
                }

                let mut message = json!({
                    "type": "open",
                    "modal": "visualPage",
                    "url": url,
                    "title": title,
                });
                if beside && app.gx_air_on() {
                    message["place"] = json!("beside");
                }
                if let Some(remote_project) = remote_project {
                    message["remoteMachineId"] = json!(remote_project.remote_machine_id);
                    message["remoteProjectId"] = json!(remote_project.project_id);
                }
                if let (Some(m), Some(p), Some(s)) =
                    (owner_machine_id, owner_project_id, owner_session_id)
                {
                    message["ownerMachineId"] = json!(m);
                    message["ownerProjectId"] = json!(p);
                    message["ownerSessionId"] = json!(s);
                }
                app.open_gpui_visual_page_modal(&message, cx);
            });
        })
        .detach();
    }

    /// Called whenever the joined Inbox list updates on startup: if we are waiting to reopen an
    /// Inbox card / Catch up item, opens it as soon as the item appears in the live Inbox list.
    pub(crate) fn try_restore_open_inbox_reading(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = &self.pending_open_reading_restore else {
            return;
        };
        if pending.awaiting_page_check {
            return;
        }
        if Instant::now() >= pending.deadline {
            self.pending_open_reading_restore = None;
            return;
        }
        let SavedReading::InboxRunItem {
            item_key,
            run_kind,
            within,
            page_id,
            machine_id,
            floats,
            for_agents,
            wants_full,
            scroll_y,
            reply_write,
            reply_text,
            tick_labels,
        } = pending.reading.clone()
        else {
            return;
        };
        if self.native_app_modal_kind().is_some() || self.inbox_run().is_some() {
            self.pending_open_reading_restore = None;
            return;
        }
        if self
            .gx_store
            .inbox
            .item_is_settling(&item_key, page_id.as_deref())
            || page_id.as_deref().is_some_and(|pid| {
                crate::app::pending_actions::page_answers_wait(pid, machine_id.as_deref(), cx)
            })
        {
            self.pending_open_reading_restore = None;
            return;
        }

        let write = reply_write.as_deref().and_then(inbox_write_from_str);
        let reopened = self.restore_inbox_run_item(
            &item_key,
            run_kind_from_str(&run_kind),
            within,
            floats,
            for_agents,
            write,
            cx,
        );
        if !reopened {
            return;
        }
        self.pending_open_reading_restore = None;
        self.show_inbox_page(cx);
        let restore = PendingInboxRunUiRestore {
            item_key,
            scroll_y,
            wants_full,
            reply_write: write,
            reply_text,
            tick_labels,
        };
        if let Some(inbox) = self
            .islands_inbox()
            .cloned()
            .or_else(|| self.inbox_takeover.clone())
        {
            inbox.update(cx, |page, cx| {
                page.stage_run_ui_restore(restore);
                cx.notify();
            });
        } else {
            self.pending_inbox_run_ui_restore = Some(restore);
        }
    }

    /// Called when a chat view's `workDock` snapshot updates on startup: reopens the saved
    /// floating Inbox card for that chat if its row is still open in `workDock`.
    pub(crate) fn try_restore_open_chat_dock_card(
        &mut self,
        chat: &gpui::Entity<crate::app::native_chat::state::NativeChatView>,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = &self.pending_open_reading_restore else {
            return;
        };
        if pending.awaiting_page_check {
            return;
        }
        if Instant::now() >= pending.deadline {
            self.pending_open_reading_restore = None;
            return;
        }
        let SavedReading::ChatDockCard {
            machine_id,
            project_id,
            session_id,
            row_key,
            for_agents,
            scroll_y,
        } = pending.reading.clone()
        else {
            return;
        };
        if self.native_app_modal_kind().is_some() || self.inbox_run().is_some() {
            self.pending_open_reading_restore = None;
            return;
        }
        let matches = PageOwnerChat::of_chat(&chat.read(cx).config).is_some_and(|owner| {
            owner.machine_id == machine_id
                && owner.project_id == project_id
                && owner.session_id == session_id
        });
        if !matches {
            return;
        }
        let restored = chat.update(cx, |view, cx| {
            view.restore_dock_modal_snapshot(&row_key, for_agents, scroll_y, cx)
        });
        if restored {
            self.pending_open_reading_restore = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_page_open_check_skips_answered_retired_withdrawn_or_missing() {
        assert!(visual_page_is_still_open(&json!({
            "exists": true,
            "retired": false,
            "answered": false,
            "withdrawnByUser": false,
            "questionsLeft": true,
        })));
        assert!(!visual_page_is_still_open(&json!({
            "exists": false,
            "retired": false,
            "answered": false,
            "withdrawnByUser": false,
        })));
        assert!(!visual_page_is_still_open(&json!({
            "exists": true,
            "retired": true,
            "answered": false,
            "withdrawnByUser": false,
        })));
        assert!(!visual_page_is_still_open(&json!({
            "exists": true,
            "retired": false,
            "answered": true,
            "withdrawnByUser": false,
        })));
        assert!(!visual_page_is_still_open(&json!({
            "exists": true,
            "retired": false,
            "answered": false,
            "withdrawnByUser": true,
        })));
        // Older gxservers (15.0.2/14.3.0) omit `exists` and emit `questionsLeft: false`,
        // `createdAtMs: null`, `refreshable: false` when a page is missing.
        assert!(!visual_page_is_still_open(&json!({
            "answered": false,
            "questionsLeft": false,
            "createdAtMs": null,
            "refreshable": false,
        })));
        assert!(visual_page_is_still_open(&json!({
            "answered": false,
            "questionsLeft": true,
            "createdAtMs": 1_700_000_000_000_i64,
        })));
        assert!(visual_page_is_still_open(&json!({
            "answered": false,
            "questionsLeft": false,
            "projectId": "P1",
        })));
        assert!(!visual_page_is_still_open(&json!({
            "answered": true,
            "questionsLeft": false,
            "createdAtMs": 1_700_000_000_000_i64,
        })));
        assert!(!visual_page_is_still_open(&json!({
            "answered": false,
            "refreshable": false,
        })));
    }

    #[test]
    fn saved_reading_roundtrips_all_variants() {
        let variants = [
            SavedReading::VisualPage {
                page_id: "0123456789abcdef0123456789abcdef".into(),
                title: "Design review".into(),
                remote_machine_id: Some("mac16".into()),
                remote_project_id: Some("P1".into()),
                owner_machine_id: Some("mac16".into()),
                owner_project_id: Some("P1".into()),
                owner_session_id: Some("G1".into()),
                beside: true,
                in_files: false,
            },
            SavedReading::InboxRunItem {
                item_key: "local:P1:G1:Q12".into(),
                run_kind: "main".into(),
                within: Some("local:P1".into()),
                page_id: Some("0123456789abcdef0123456789abcdef".into()),
                machine_id: None,
                floats: false,
                for_agents: true,
                wants_full: false,
                scroll_y: 245.5,
                reply_write: Some("reply".into()),
                reply_text: Some("Let's ship option B".into()),
                tick_labels: vec!["Option A".into(), "Option C".into()],
            },
            SavedReading::ChatDockCard {
                machine_id: "local".into(),
                project_id: "P1".into(),
                session_id: "G1".into(),
                row_key: "ask:Q99".into(),
                for_agents: false,
                scroll_y: 120.0,
            },
        ];
        for variant in variants {
            let encoded = serde_json::to_string(&variant).unwrap();
            let decoded: SavedReading = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, variant);
        }
    }
}
