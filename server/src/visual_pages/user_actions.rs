//! User-initiated Live page actions: "Ask for changes…" (`<ghostex-page-change>`) and
//! "Withdraw page" (instant local hide, 10-second Undo window, then passive
//! `<ghostex-page-withdrawn>` to the owning agent or coordinator).
//!
//! CDXC:LivePages 2026-12-21 DECISION:
//! Since 2026-12-24 the apps offer Dismiss in place of Withdraw page (`dismissed.rs`); only phones
//! from before that still call it. User picks on the options page (W770) and implementation-plan page (`f46273a1`):
//! - Short labels: "Ask for changes…" and "Withdraw page" in both ⋯ menus (Inbox row after
//!   Snooze; Live page under a new "Ask the agent" section) plus an "Ask for changes" button in
//!   question pages' send bar (`seen-only-bar: A`, inline drawer `change-box: A`).
//! - Withdraw happens right away with a 10-second Undo window (Recent row + Undo toast) before
//!   telling the agent passively on its next turn (zero wasted wake).
//! - Finished-but-intact worker threads reopen directly on Ask for changes (with a passive
//!   coordinator digest line); deleted, archived, or worktree-cleaned threads fall back to their
//!   parent coordinator (`finished-routing: A`).
//! - Never sets `answeredAt` on Ask for changes (preserves `draft` for `draft_carry` when the
//!   agent runs `ghostex show --replaces <id>`) and never fires `AfterApproval` standing rules.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use axum::{
    body::{to_bytes, Body},
    http::{header, StatusCode},
    response::IntoResponse,
};
use ghostex_gx_chat_core::questions::resource_index::{
    PageUpdatingInfo, ReplacedPageRef, ResourceEntry,
};
use serde_json::{json, Map, Value};

use super::{
    retire,
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{
        is_page_id, read_record, read_record_shared, read_record_shared_checked, update_record,
        visual_pages_dir, RecordRead,
    },
};
use crate::{
    domain::{read_domain_rpc_params, DomainRepository, DomainStateError},
    protocol::rpc_success,
    server::{domain_error_response, routed_json, AppState, RoutedResponse},
};

pub(crate) const WITHDRAW_VISUAL_PAGE_ENDPOINT: &str = "/api/withdrawVisualPage";
pub(crate) const UNDO_WITHDRAW_VISUAL_PAGE_ENDPOINT: &str = "/api/undoWithdrawVisualPage";
pub(crate) const REQUEST_VISUAL_PAGE_CHANGES_ENDPOINT: &str = "/api/requestVisualPageChanges";

pub(super) const REQUEST_CHANGES_SUFFIX: &str = "/request-changes";
pub(super) const CHANGE_NOTE_MAX_CHARS: usize = 16_000;
/// How the page kit names what is written under a question or choice, and in its closing box.
const NOTE_ENDING: &str = " (note)";
const CLOSING_NOTES: &str = "Additional notes";
const WITHDRAW_UNDO_WINDOW_MS: i64 = 10_000;
const WITHDRAW_UNDO_GRACE_MS: i64 = 1_500;
pub(super) const CHANGE_DELIVERY_PREFIX: &str = "visual-page-change-";

#[derive(Default)]
struct ChangeRequestIndex {
    hydrated: bool,
    /// Page IDs with an active `changeRequest`, mapped to the highest `requestedAtMs` observed
    /// so a stale prune/clear can never erase a concurrently-created newer change request.
    pages: HashMap<String, i64>,
}

#[derive(Default)]
struct DirChangeRequestState {
    /// Serializes the one-time startup/lazy hydration scan without holding `inner` across disk I/O.
    hydrate_lock: Mutex<()>,
    inner: Mutex<ChangeRequestIndex>,
}

fn change_request_states() -> &'static Mutex<HashMap<PathBuf, Arc<DirChangeRequestState>>> {
    static STATES: OnceLock<Mutex<HashMap<PathBuf, Arc<DirChangeRequestState>>>> = OnceLock::new();
    STATES.get_or_init(Default::default)
}

fn dir_change_request_state(state_dir: &Path) -> Arc<DirChangeRequestState> {
    let mut guard = change_request_states()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(
        guard
            .entry(state_dir.to_path_buf())
            .or_insert_with(|| Arc::new(DirChangeRequestState::default())),
    )
}

pub(super) fn note_active_change_request(state_dir: &Path, page_id: &str, requested_at_ms: i64) {
    let dir_state = dir_change_request_state(state_dir);
    let mut guard = dir_state
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .pages
        .entry(page_id.to_string())
        .and_modify(|prev| *prev = (*prev).max(requested_at_ms))
        .or_insert(requested_at_ms);
}

pub(super) fn forget_active_change_request(
    state_dir: &Path,
    page_id: &str,
    up_to_requested_at_ms: Option<i64>,
) {
    let dir_state = dir_change_request_state(state_dir);
    let mut guard = dir_state
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match up_to_requested_at_ms {
        Some(ms) => {
            if guard.pages.get(page_id).is_some_and(|&stored| stored <= ms) {
                guard.pages.remove(page_id);
            }
        }
        None => {
            guard.pages.remove(page_id);
        }
    }
}

struct VisualPagesIndexScan {
    withdrawals: Vec<(String, String, i64)>,
    change_requests: HashMap<String, i64>,
    complete: bool,
}

/// Scans `visual-pages/*.json` once to hydrate active `changeRequest` IDs (and optionally
/// pending user withdrawals at startup), skipping JSON parsing on records whose bytes contain
/// neither key. Marks `complete = true` only when `visual-pages/` does not exist (`NotFound`) or
/// every directory entry and page file was read without non-`NotFound` I/O errors.
fn scan_visual_pages_for_index(
    state_dir: &Path,
    collect_withdrawals: bool,
) -> VisualPagesIndexScan {
    let pages_dir = visual_pages_dir(state_dir);
    let entries = match std::fs::read_dir(&pages_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return VisualPagesIndexScan {
                withdrawals: Vec::new(),
                change_requests: HashMap::new(),
                complete: true,
            };
        }
        Err(_) => {
            return VisualPagesIndexScan {
                withdrawals: Vec::new(),
                change_requests: HashMap::new(),
                complete: false,
            };
        }
    };
    let mut withdrawals = Vec::new();
    let mut change_requests = HashMap::new();
    let mut complete = true;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_page_id(stem) {
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        if let Ok(text) = std::str::from_utf8(&bytes) {
            let has_cr = text.contains("\"changeRequest\"");
            let has_w = collect_withdrawals && text.contains("\"withdrawn\"");
            if !has_cr && !has_w {
                continue;
            }
        }
        let Ok(record) = serde_json::from_slice::<Value>(&bytes) else {
            complete = false;
            continue;
        };
        if let Some(cr) = record.get("changeRequest").and_then(Value::as_object) {
            let req_ms = cr.get("requestedAtMs").and_then(Value::as_i64).unwrap_or(0);
            change_requests.insert(stem.to_string(), req_ms);
        }
        if collect_withdrawals {
            if let Some(w) = record.get("withdrawn").and_then(Value::as_object) {
                if w.get("by").and_then(Value::as_str) == Some("user")
                    && w.get("notifiedAt").is_none_or(Value::is_null)
                {
                    let token = w
                        .get("undoToken")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let until = w.get("undoUntilMs").and_then(Value::as_i64).unwrap_or(0);
                    withdrawals.push((stem.to_string(), token, until));
                }
            }
        }
    }
    VisualPagesIndexScan {
        withdrawals,
        change_requests,
        complete,
    }
}

/// Normalized titles of Live pages currently holding an active `changeRequest` on `coordinator`
/// (`None` when the visual-pages scan was incomplete so callers never drop on I/O errors).
pub(crate) fn active_change_request_titles_for_coordinator(
    state_dir: &Path,
    db: &rusqlite::Connection,
    coordinator: &(String, String),
) -> Option<std::collections::HashSet<String>> {
    let dir_state = dir_change_request_state(state_dir);
    let candidates: Vec<(String, i64)> = {
        let guard = dir_state
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.hydrated {
            guard
                .pages
                .iter()
                .map(|(id, &ms)| (id.clone(), ms))
                .collect()
        } else {
            drop(guard);
            let _hydrate_guard = dir_state
                .hydrate_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let guard = dir_state
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.hydrated {
                guard
                    .pages
                    .iter()
                    .map(|(id, &ms)| (id.clone(), ms))
                    .collect()
            } else {
                drop(guard);
                let scan = scan_visual_pages_for_index(state_dir, false);
                let mut guard = dir_state
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                for (id, req_ms) in scan.change_requests {
                    guard
                        .pages
                        .entry(id)
                        .and_modify(|prev| *prev = (*prev).max(req_ms))
                        .or_insert(req_ms);
                }
                if scan.complete {
                    guard.hydrated = true;
                } else {
                    return None;
                }
                guard
                    .pages
                    .iter()
                    .map(|(id, &ms)| (id.clone(), ms))
                    .collect()
            }
        }
    };
    let mut titles = std::collections::HashSet::new();
    for (page_id, _) in candidates {
        let record = match read_record_shared_checked(state_dir, &page_id) {
            RecordRead::Found(record) => record,
            RecordRead::Missing => continue,
            RecordRead::ReadFailed => return None,
        };
        if !record["changeRequest"].is_object()
            || record.get("answeredAt").is_some_and(|at| !at.is_null())
            || record.get("retiredAt").is_some_and(|at| !at.is_null())
            || record
                .pointer("/replacedBy/id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
        {
            continue;
        }
        if chats_for_page(db, &page_id, &record)
            .iter()
            .any(|chat| chat == coordinator)
        {
            let raw = record
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Live page");
            let norm = crate::coordinators::normalized_clipped_title(raw);
            if !norm.is_empty() {
                titles.insert(norm);
            }
        }
    }
    Some(titles)
}

fn active_change_request_candidates(state_dir: &Path) -> Vec<(String, i64)> {
    let dir_state = dir_change_request_state(state_dir);
    {
        let guard = dir_state
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.hydrated {
            if guard.pages.is_empty() {
                return Vec::new();
            }
            return guard
                .pages
                .iter()
                .map(|(id, &ms)| (id.clone(), ms))
                .collect();
        }
    }
    let _hydrate_guard = dir_state
        .hydrate_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    {
        let guard = dir_state
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.hydrated {
            if guard.pages.is_empty() {
                return Vec::new();
            }
            return guard
                .pages
                .iter()
                .map(|(id, &ms)| (id.clone(), ms))
                .collect();
        }
    }
    let scan = scan_visual_pages_for_index(state_dir, false);
    let mut guard = dir_state
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (id, req_ms) in scan.change_requests {
        guard
            .pages
            .entry(id)
            .and_modify(|prev| *prev = (*prev).max(req_ms))
            .or_insert(req_ms);
    }
    if scan.complete {
        guard.hydrated = true;
    }
    if guard.pages.is_empty() {
        return Vec::new();
    }
    guard
        .pages
        .iter()
        .map(|(id, &ms)| (id.clone(), ms))
        .collect()
}

fn withdraw_undo_window_ms() -> i64 {
    std::env::var("GXSERVER_TEST_WITHDRAW_UNDO_MS")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&ms| ms > 0)
        .unwrap_or(WITHDRAW_UNDO_WINDOW_MS)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Whether `path` is `POST /visual/<32-hex-id>/request-changes`.
pub(crate) fn is_request_changes_route(path: &str) -> bool {
    path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)
        .and_then(|tail| tail.strip_suffix(REQUEST_CHANGES_SUFFIX))
        .is_some_and(is_page_id)
}

fn request_changes_page_id(path: &str) -> Option<&str> {
    path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)
        .and_then(|tail| tail.strip_suffix(REQUEST_CHANGES_SUFFIX))
        .filter(|id| is_page_id(id))
}

/// Resolved destination for a Live page's "Ask for changes…" or "Withdraw page".
#[derive(Clone, Debug)]
pub(crate) struct PageTargetInfo {
    pub(crate) server_id: String,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) title: String,
    /// `"working" | "idle" | "asleep" | "finished_reopen" | "coordinator_fallback" |
    ///   "remote_online" | "remote_offline" | "closed"`
    pub(crate) state: String,
    /// Plain-language line for the note box header (no internal IDs).
    pub(crate) hint: String,
    pub(crate) computer_name: Option<String>,
    /// The chat's logo on the page (`chat_logo`); null where nobody can say which agent it is.
    pub(crate) logo: Value,
    pub(crate) can_ask_for_changes: bool,
    pub(crate) is_thread_direct: bool,
    pub(crate) is_lead: bool,
    pub(crate) coordinator: Option<(String, String)>,
}

impl PageTargetInfo {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "title": self.title,
            "state": self.state,
            "hint": self.hint,
            "computerName": self.computer_name,
            "logo": self.logo,
            "canAskForChanges": self.can_ask_for_changes,
        })
    }

    /// A page whose chat is gone.
    fn closed() -> Self {
        Self {
            server_id: String::new(),
            project_id: String::new(),
            session_id: String::new(),
            title: "Closed chat".to_string(),
            state: "closed".to_string(),
            hint: "The original chat is closed.".to_string(),
            computer_name: None,
            logo: Value::Null,
            can_ask_for_changes: false,
            is_thread_direct: false,
            is_lead: false,
            coordinator: None,
        }
    }

    pub(crate) fn target_ref(&self) -> String {
        format!("{}:{}:{}", self.server_id, self.project_id, self.session_id)
    }
}

fn session_live_state(session: &Value) -> &'static str {
    let lifecycle = session
        .get("lifecycleState")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if lifecycle.eq_ignore_ascii_case("done") || lifecycle.eq_ignore_ascii_case("archived") {
        return "finished_reopen";
    }
    let working = session
        .pointer("/runtimeSettings/agentActivity/working")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if working {
        return "working";
    }
    let runtime_state = session
        .pointer("/runtimeSettings/sessionState")
        .or_else(|| session.get("state"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let sleeping = session
        .pointer("/runtimeSettings/sleepState/sleeping")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || matches!(
            runtime_state.to_ascii_lowercase().as_str(),
            "asleep" | "sleeping" | "stopped" | "dormant" | "exited"
        );
    if sleeping {
        "asleep"
    } else {
        "idle"
    }
}

fn session_title(session: &Value) -> String {
    session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("the agent")
        .to_string()
}

/// How a page draws the chat's logo: the artwork as a mask, and the agent's own colour. White
/// artwork takes the page's text colour instead (`color` null), as in the chat. A coordinator has
/// the crown, and an agent without artwork the robot's face.
fn chat_logo(
    db: &rusqlite::Connection,
    repo: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> Value {
    use ghostex_gx_core::{colored_agent_logo, encode_uri_component};
    let coordinator = crate::coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some();
    if coordinator {
        let crown =
            include_str!("../../../apps/desktop/assets/titlebar/coordinator-crown-points.svg");
        let url = format!("data:image/svg+xml,{}", encode_uri_component(crown.trim()));
        return json!({ "url": url, "color": null });
    }
    let project = repo.get_project(project_id).ok().flatten();
    let icon = crate::presentation::session_agent_icon(project.as_ref(), session)
        .filter(|icon| colored_agent_logo(icon).is_some())
        .unwrap_or_else(|| "acp".to_string());
    agent_logo(&icon)
}

/// The logo of the agent with this artwork id; null without artwork.
pub(super) fn agent_logo(icon: &str) -> Value {
    use ghostex_gx_core::{agent_logo_color, colored_agent_logo};
    let Some(url) = colored_agent_logo(icon) else {
        return Value::Null;
    };
    let color = agent_logo_color(icon).filter(|color| !matches!(*color, "#ffffff" | "#edecec"));
    json!({ "url": url, "color": color })
}

fn local_session_hint(title: &str, state: &str) -> String {
    match state {
        "asleep" => format!("goes to {title}, which is asleep and wakes for it"),
        "finished_reopen" => format!("goes to {title}, which reopens for it"),
        "working" => format!("goes to {title}"),
        _ => format!("goes to {title}"),
    }
}

/// Resolves the target agent/coordinator/computer for `record` without mutating any state.
pub(crate) fn resolve_page_target(
    db: &rusqlite::Connection,
    local_server_id: &str,
    record: &Value,
) -> Option<PageTargetInfo> {
    let owner_ref = record["sessionRef"].as_str().unwrap_or_default().trim();
    let reply_to_ref = super::store::reply_session_ref(record);
    let primary_ref = reply_to_ref.unwrap_or(owner_ref);
    if primary_ref.is_empty() {
        return None;
    }

    let (server_id, _) = primary_ref.split_once(':')?;
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(primary_ref)
    else {
        return None;
    };

    // Remote computer target.
    if server_id != local_server_id {
        let computer = crate::connected_computers::find(server_id);
        let comp_name = computer
            .as_ref()
            .map(|c| c.name.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| server_id.to_string());
        let online = computer
            .as_ref()
            .is_some_and(|c| c.agent_access && c.waiting_message().is_none());
        let title = record
            .pointer("/fromThread/title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(comp_name.as_str())
            .to_string();
        let (state, hint) = if online {
            (
                "remote_online".to_string(),
                format!("goes to {title} on {comp_name}"),
            )
        } else {
            (
                "remote_offline".to_string(),
                format!("goes to {title} on {comp_name} when it reconnects"),
            )
        };
        return Some(PageTargetInfo {
            server_id: server_id.to_string(),
            project_id,
            session_id,
            title,
            state,
            hint,
            computer_name: Some(comp_name),
            logo: Value::Null,
            can_ask_for_changes: true,
            is_thread_direct: false,
            is_lead: false,
            coordinator: None,
        });
    }

    let repo = DomainRepository::new(db, local_server_id);
    // Determine if this page originated from a coordinator worker thread or lead worker.
    let thread_record = crate::coordinators::read_thread(db, &project_id, &session_id)
        .ok()
        .flatten();
    let lead_link = crate::agents::lead_links::read_lead_link(db, &project_id, &session_id)
        .ok()
        .flatten();
    let owner_key = match crate::agent_hooks::probing::parse_global_session_ref(owner_ref) {
        (Some(p), Some(s)) if p != project_id || s != session_id => Some((p, s)),
        _ => None,
    };
    let parent_coordinator: Option<(String, String)> = if let Some(ref tr) = thread_record {
        if !tr.coordinator_project_id.is_empty() && !tr.coordinator_session_id.is_empty() {
            Some(tr.coordinator_key())
        } else {
            owner_key.clone()
        }
    } else if let Some(ref link) = lead_link {
        Some(link.lead_key())
    } else {
        owner_key.clone()
    };
    let is_worker_page = reply_to_ref.is_some() || thread_record.is_some() || lead_link.is_some();

    // Check if the primary local session is still deliverable (intact on disk, not cleaned).
    if let Ok(Some(session)) = repo.get_session(&project_id, &session_id) {
        if crate::work_mode::cleaned_thread_wake_refusal(&session).is_none() {
            let title = session_title(&session);
            let live = session_live_state(&session);
            let hint = local_session_hint(&title, live);
            let logo = chat_logo(db, &repo, &project_id, &session_id, &session);
            return Some(PageTargetInfo {
                server_id: local_server_id.to_string(),
                project_id,
                session_id,
                title,
                state: live.to_string(),
                hint,
                computer_name: None,
                logo,
                can_ask_for_changes: true,
                is_thread_direct: is_worker_page && parent_coordinator.is_some(),
                is_lead: lead_link.is_some() && thread_record.is_none(),
                coordinator: parent_coordinator,
            });
        }
    }

    // Primary worker thread is deleted, archived, or worktree-cleaned: fall back to parent
    // coordinator (including coordinator_threads lookup for keepLocal pages).
    if let Some((coord_p, coord_s)) = parent_coordinator {
        if let Ok(Some(coord_session)) = repo.get_session(&coord_p, &coord_s) {
            if crate::work_mode::cleaned_thread_wake_refusal(&coord_session).is_none() {
                let title = session_title(&coord_session);
                let logo = chat_logo(db, &repo, &coord_p, &coord_s, &coord_session);
                return Some(PageTargetInfo {
                    server_id: local_server_id.to_string(),
                    project_id: coord_p,
                    session_id: coord_s,
                    title: title.clone(),
                    state: "coordinator_fallback".to_string(),
                    hint: format!("goes to {title}, which picks this thread up again"),
                    computer_name: None,
                    logo,
                    can_ask_for_changes: true,
                    is_thread_direct: false,
                    is_lead: false,
                    coordinator: None,
                });
            }
        }
    }

    // Original standalone session (and any parent coordinator) is gone or closed.
    Some(PageTargetInfo {
        server_id: local_server_id.to_string(),
        project_id,
        session_id,
        ..PageTargetInfo::closed()
    })
}

/// Resolves target + action availability for `/api/readVisualPageSource` and `serve.rs`.
pub(crate) fn page_action_info(
    paths: &crate::paths::GxserverPaths,
    local_server_id: &str,
    record: &Value,
    answered: bool,
) -> PageActionSummary {
    let replaced = record
        .get("replacedBy")
        .and_then(|r| r.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    let withdrawn_obj = record.get("withdrawn").and_then(Value::as_object);
    let withdrawn_by_user = withdrawn_obj
        .and_then(|w| w.get("by"))
        .and_then(Value::as_str)
        == Some("user");
    let withdraw_undo_until_ms = withdrawn_obj
        .filter(|w| w.get("notifiedAt").is_none_or(Value::is_null))
        .and_then(|w| w.get("undoUntilMs"))
        .and_then(Value::as_i64);
    let retired = record.get("retiredAt").is_some();
    let updating = parse_change_request(record);
    let target = crate::storage::open_gxserver_database(paths)
        .ok()
        .and_then(|db| resolve_page_target(&db, local_server_id, record));
    let open = !answered && !replaced && !retired;
    let can_ask_for_changes = open && target.as_ref().is_some_and(|t| t.can_ask_for_changes);
    let can_withdraw = open;
    PageActionSummary {
        can_ask_for_changes,
        can_withdraw,
        withdrawn_by_user,
        withdraw_undo_until_ms,
        updating,
        target,
    }
}

pub(crate) struct PageActionSummary {
    pub(crate) can_ask_for_changes: bool,
    pub(crate) can_withdraw: bool,
    pub(crate) withdrawn_by_user: bool,
    pub(crate) withdraw_undo_until_ms: Option<i64>,
    pub(crate) updating: Option<PageUpdatingInfo>,
    pub(crate) target: Option<PageTargetInfo>,
}

fn parse_change_request(record: &Value) -> Option<PageUpdatingInfo> {
    let req = record.get("changeRequest")?.as_object()?;
    Some(PageUpdatingInfo {
        note: req
            .get("note")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        requested_at_ms: req
            .get("requestedAtMs")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        target_title: req
            .get("targetTitle")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        target_state: req
            .get("targetState")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        computer_name: req
            .get("computerName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    })
}

/// Hydrates additive Live page fields (`replaced_by`, `withdrawn_by_user`,
/// `withdraw_undo_until_ms`, `updating`) on a `ResourceEntry` directly from the cached
/// `<id>.json` record. Never alters `entry.status` outside the v11.2.1-safe allowlist.
pub(crate) fn hydrate_page_resource_entry(root_dir: &Path, entry: &mut ResourceEntry) {
    if entry.kind != "page" || !is_page_id(&entry.id) {
        return;
    }
    let Some(record) = super::gone::record_or_note(root_dir, &entry.id) else {
        return;
    };
    if let Some(rep) = record.get("replacedBy").and_then(Value::as_object) {
        if let Some(rep_id) = rep
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| is_page_id(id))
        {
            let rep_title = rep
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Live page")
                .to_string();
            let rep_url = entry.url.as_deref().and_then(|u| {
                let prefix = u.rsplit_once("/visual/")?.0;
                Some(format!("{prefix}/visual/{rep_id}"))
            });
            entry.replaced_by = Some(ReplacedPageRef {
                id: rep_id.to_string(),
                title: rep_title,
                url: rep_url,
            });
        }
    }
    if let Some(w) = record.get("withdrawn").and_then(Value::as_object) {
        if w.get("by").and_then(Value::as_str) == Some("user") {
            entry.withdrawn_by_user = true;
            if let Some(at_ms) = w.get("atMs").and_then(Value::as_i64) {
                entry.settled_at_ms =
                    Some(entry.settled_at_ms.map_or(at_ms, |prev| prev.max(at_ms)));
            }
            if w.get("notifiedAt").is_none_or(Value::is_null) {
                let until = w.get("undoUntilMs").and_then(Value::as_i64);
                if until.is_some_and(|u| u > now_ms()) {
                    entry.withdraw_undo_until_ms = until;
                }
            }
        }
    }
    entry.taken_back_at_ms = super::take_back::taken_back_at(&record);
    entry.over_because = record
        .get("overBecause")
        .and_then(Value::as_str)
        .map(str::to_string);
    if entry.status == "waiting" {
        entry.asks_to_merge =
            !entry.seen_only() && super::questions::stored_page_asks_to_merge(root_dir, &entry.id);
        entry.updating = parse_change_request(&record);
        if let Some(ref info) = entry.updating {
            note_active_change_request(root_dir, &entry.id, info.requested_at_ms);
        }
    } else {
        entry.updating = None;
    }
}

pub(super) fn page_id_from_rpc(body: &Value) -> Result<String, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    params
        .get("pageId")
        .or_else(|| params.get("id"))
        .and_then(Value::as_str)
        .and_then(retire::page_id_of)
        .ok_or_else(|| DomainStateError::bad_request("This call requires a valid pageId."))
}

pub(super) fn chats_for_page(
    db: &rusqlite::Connection,
    id: &str,
    record: &Value,
) -> Vec<(String, String)> {
    let publisher = record
        .get("sessionRef")
        .and_then(Value::as_str)
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .and_then(|parsed| match parsed {
            (Some(project_id), Some(session_id)) => Some((project_id, session_id)),
            _ => None,
        });
    retire::chats_showing(db, id, publisher)
}

pub(super) fn bump_and_emit_chats(state: &AppState, chats: &[(String, String)]) {
    for (project_id, session_id) in chats {
        crate::session_chat_resources::invalidate_session(project_id, session_id);
        crate::session_chat_queue::bump_inbox_version(project_id, session_id);
        retire::emit_frame(state, project_id, session_id);
    }
}

/// `POST /api/withdrawVisualPage` `{ pageId }`: hides the page from Pings right away, records a
/// reversible 10-second Undo window (preserving `draft`), and schedules the passive
/// `<ghostex-page-withdrawn>` notification once the 10 seconds pass.
pub(crate) async fn handle_withdraw_http(
    state: &Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let id = match page_id_from_rpc(body) {
        Ok(id) => id,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let state_clone = state.clone();
    let result = tokio::task::spawn_blocking(move || withdraw_page_sync(&state_clone, &id)).await;
    match result {
        Ok(Ok(outcome)) => {
            if let Some((page_id, token, delay_ms)) = outcome.schedule {
                spawn_withdraw_timer(state.clone(), page_id, token, delay_ms);
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, outcome.payload),
            )
        }
        Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
        Err(_) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: "Could not withdraw the page.".to_string(),
            },
        ),
    }
}

struct WithdrawOutcome {
    payload: Value,
    schedule: Option<(String, String, u64)>,
}

fn withdraw_page_sync(state: &AppState, id: &str) -> Result<WithdrawOutcome, DomainStateError> {
    let dir = &state.paths.root_dir;
    let Some(existing) = read_record(dir, id) else {
        return Err(DomainStateError {
            code: "notFound",
            message: "No such page.".to_string(),
        });
    };
    if super::questions::answered_in(&existing) {
        return Err(DomainStateError {
            code: "conflict",
            message: "This page is already answered.".to_string(),
        });
    }
    if existing
        .get("replacedBy")
        .and_then(|r| r.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        return Err(DomainStateError {
            code: "conflict",
            message: "A newer version already replaced this page.".to_string(),
        });
    }
    // Idempotent if already withdrawn by user with active Undo window.
    if let Some(w) = existing.get("withdrawn").and_then(Value::as_object) {
        if w.get("by").and_then(Value::as_str) == Some("user") {
            let until = w.get("undoUntilMs").and_then(Value::as_i64);
            let token = w
                .get("undoToken")
                .and_then(Value::as_str)
                .map(str::to_string);
            return Ok(WithdrawOutcome {
                payload: json!({
                    "pageId": id,
                    "withdrawn": true,
                    "undoUntilMs": until,
                    "undoToken": token,
                }),
                schedule: None,
            });
        }
    }

    let now = now_ms();
    let window = withdraw_undo_window_ms();
    let undo_until_ms = now + window;
    let undo_token = uuid::Uuid::new_v4().simple().to_string();
    let retired_at = now_rfc3339();
    let title = existing
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Live page")
        .to_string();

    let updated = update_record(dir, id, |record| {
        if super::questions::answered_in(record) {
            return None;
        }
        record["retiredAt"] = json!(retired_at);
        record["withdrawn"] = json!({
            "by": "user",
            "at": retired_at,
            "atMs": now,
            "undoUntilMs": undo_until_ms,
            "undoToken": undo_token,
            "notifiedAt": Value::Null,
        });
        if let Some(obj) = record.as_object_mut() {
            obj.remove("changeRequest");
        }
        Some(record.clone())
    })
    .ok_or_else(|| DomainStateError {
        code: "conflict",
        message: "Could not withdraw this page.".to_string(),
    })?;

    forget_active_change_request(dir, id, None);
    retire::remember_retired(id);
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let chats = chats_for_page(&db, id, &updated);
        for (project_id, session_id) in &chats {
            let _ = retire::note_retired_in_session(&db, project_id, session_id, id);
            let _ =
                crate::session_chat_open_questions::set_removed(state, project_id, session_id, id);
            crate::coordinators::drop_page_update(
                &db,
                &(project_id.clone(), session_id.clone()),
                &title,
            );
        }
        bump_and_emit_chats(state, &chats);
    }

    Ok(WithdrawOutcome {
        payload: json!({
            "pageId": id,
            "title": title,
            "withdrawn": true,
            "undoUntilMs": undo_until_ms,
            "undoToken": undo_token,
        }),
        schedule: Some((id.to_string(), undo_token, window.max(1) as u64)),
    })
}

fn spawn_withdraw_timer(state: Arc<AppState>, page_id: String, undo_token: String, delay_ms: u64) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        finalize_user_withdrawal(state, page_id, undo_token).await;
    });
}

/// `POST /api/undoWithdrawVisualPage` `{ pageId, undoToken? }`: reverses a user-initiated
/// withdrawal within its 10-second Undo window (before the agent is notified), clearing
/// `retired_memo()`, `sessionChatPagesRetired`, `sessionChatQuestionsRemoved`, and restoring
/// `session_chat_resources` status to `"waiting"` with `draft` untouched.
pub(crate) async fn handle_undo_withdraw_http(
    state: &Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let id = match page_id_from_rpc(body) {
        Ok(id) => id,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let supplied_token = read_domain_rpc_params(body).ok().and_then(|p| {
        p.get("undoToken")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let state_clone = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        undo_withdraw_page_sync(&state_clone, &id, supplied_token.as_deref())
    })
    .await;
    match result {
        Ok(Ok(payload)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, payload),
        ),
        Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
        Err(_) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: "Could not undo the withdrawal.".to_string(),
            },
        ),
    }
}

fn undo_withdraw_page_sync(
    state: &AppState,
    id: &str,
    supplied_token: Option<&str>,
) -> Result<Value, DomainStateError> {
    let dir = &state.paths.root_dir;
    let now = now_ms();
    let restored = update_record(dir, id, |record| {
        let w = record.get("withdrawn")?.as_object()?;
        if w.get("by").and_then(Value::as_str) != Some("user") {
            return None;
        }
        if !w.get("notifiedAt").is_none_or(Value::is_null) {
            return None;
        }
        let until = w.get("undoUntilMs").and_then(Value::as_i64).unwrap_or(0);
        if now > until + WITHDRAW_UNDO_GRACE_MS {
            return None;
        }
        if let Some(expected) = w.get("undoToken").and_then(Value::as_str) {
            if let Some(given) = supplied_token {
                if given != expected {
                    return None;
                }
            }
        }
        if let Some(obj) = record.as_object_mut() {
            obj.remove("retiredAt");
            obj.remove("withdrawn");
        }
        Some(record.clone())
    })
    .ok_or_else(|| DomainStateError {
        code: "conflict",
        message: "The 10-second Undo window has already ended.".to_string(),
    })?;

    // Reverse all in-memory & SQLite retirement state.
    retire::forget_retired(id);
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let chats = chats_for_page(&db, id, &restored);
        for (project_id, session_id) in &chats {
            let _ = retire::unnote_retired_in_session(&db, project_id, session_id, id);
            crate::session_chat_resources::restore_withdrawn_page(&db, project_id, session_id, id);
            let _ = crate::session_chat_open_questions::unset_removed(
                state, project_id, session_id, id,
            );
        }
        bump_and_emit_chats(state, &chats);
    }

    Ok(json!({
        "pageId": id,
        "restored": true,
    }))
}

/// Finalizes a user withdrawal after the 10-second Undo window expires: locks out further Undo,
/// clears coordinator work waits, and records a passive `<ghostex-page-withdrawn>` note for the
/// owning agent's next turn (zero wasted wake) or forwards to a remote computer.
async fn finalize_user_withdrawal(state: Arc<AppState>, page_id: String, expected_token: String) {
    let state_clone = state.clone();
    let page_id_clone = page_id.clone();
    let finalized = tokio::task::spawn_blocking(move || {
        finalize_user_withdrawal_sync(&state_clone, &page_id_clone, &expected_token)
    })
    .await
    .ok()
    .flatten();

    let Some(FinalizedWithdraw {
        remote_target,
        title,
    }) = finalized
    else {
        return;
    };

    if let Some((server_id, project_id, session_id)) = remote_target {
        let safe_title = escape_attr(&title);
        let note = format!(
            "<ghostex-page-withdrawn page=\"{page_id}\" title=\"{safe_title}\">\nThe user withdrew this page. Stop waiting for its answers. If you still need them, ask again in a new page.\n</ghostex-page-withdrawn>"
        );
        let message =
            ghostex_gx_chat_core::session::appended_notes::system_message(&[&note]).unwrap_or(note);
        let request_id = format!("visual-page-withdrawn-{page_id}");
        let _ = crate::server::deliver_remote_page_answers(
            &server_id,
            &project_id,
            &session_id,
            message,
            &request_id,
            true,
        )
        .await;
    }
}

struct FinalizedWithdraw {
    remote_target: Option<(String, String, String)>,
    title: String,
}

fn finalize_user_withdrawal_sync(
    state: &AppState,
    id: &str,
    expected_token: &str,
) -> Option<FinalizedWithdraw> {
    let dir = &state.paths.root_dir;
    let notified_at = now_rfc3339();
    let record = update_record(dir, id, |record| {
        let w = record.get_mut("withdrawn")?.as_object_mut()?;
        if w.get("by").and_then(Value::as_str) != Some("user") {
            return None;
        }
        if !w.get("notifiedAt").is_none_or(Value::is_null) {
            return None;
        }
        let token = w
            .get("undoToken")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !expected_token.is_empty() && token != expected_token {
            return None;
        }
        w.insert("notifiedAt".to_string(), json!(notified_at));
        w.remove("undoToken");
        Some(record.clone())
    })?;

    let title = record
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Live page")
        .to_string();
    let mut remote_target = None;

    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let chats = chats_for_page(&db, id, &record);
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        for (project_id, session_id) in &chats {
            let _ = crate::session_needs_you::settle_done_statuses_for_page(
                state, &db, &repo, project_id, session_id, id,
            );
            crate::coordinators::forget_unlinked_coordinator_pages(
                &db,
                &(project_id.clone(), session_id.clone()),
                std::slice::from_ref(&id.to_string()),
            );
            crate::coordinators::clear_wait_for_withdrawn_page(
                &db,
                &(project_id.clone(), session_id.clone()),
                id,
            );
        }

        if let Some(target) = resolve_page_target(&db, state.metadata.server_id.as_str(), &record) {
            if target.server_id != state.metadata.server_id.as_str() {
                remote_target = Some((target.server_id, target.project_id, target.session_id));
            } else if target.state != "closed" {
                crate::session_chat_dismissed::record_withdrawn_page(
                    &db,
                    &target.project_id,
                    &target.session_id,
                    id,
                    &title,
                );
                if let Some(coord) = target.coordinator {
                    crate::coordinators::record_coordinator_digest(
                        &db,
                        &coord,
                        &format!(
                            "User withdrew Live page \"{title}\" (stopped waiting for its answers)"
                        ),
                    );
                }
            }
        }
        bump_and_emit_chats(state, &chats);
    }

    Some(FinalizedWithdraw {
        remote_target,
        title,
    })
}

/// Resumes any pending 10-second withdrawal timers after a gxserver restart.
pub(crate) fn resume_pending_withdrawals(state: Arc<AppState>) {
    let dir = state.paths.root_dir.clone();
    tokio::spawn(async move {
        let pending = tokio::task::spawn_blocking(move || scan_pending_withdrawals(&dir))
            .await
            .unwrap_or_default();
        let now = now_ms();
        for (id, token, undo_until_ms) in pending {
            let delay = (undo_until_ms - now).max(0) as u64;
            spawn_withdraw_timer(state.clone(), id, token, delay);
        }
    });
}

fn scan_pending_withdrawals(state_dir: &Path) -> Vec<(String, String, i64)> {
    let dir_state = dir_change_request_state(state_dir);
    let _hydrate_guard = dir_state
        .hydrate_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let scan = scan_visual_pages_for_index(state_dir, true);
    let mut guard = dir_state
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (id, req_ms) in scan.change_requests {
        guard
            .pages
            .entry(id)
            .and_modify(|prev| *prev = (*prev).max(req_ms))
            .or_insert(req_ms);
    }
    if scan.complete {
        guard.hydrated = true;
    }
    scan.withdrawals
}

/// `POST /api/requestVisualPageChanges` `{ pageId, note, draft?, pickedSoFar? }` (owner-only RPC).
pub(crate) async fn handle_request_changes_http(
    state: &Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let id = match page_id_from_rpc(body) {
        Ok(id) => id,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let params = match read_domain_rpc_params(body) {
        Ok(p) => p,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let note = params
        .get("note")
        .or_else(|| params.get("text"))
        .or_else(|| params.get("change"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let draft = params.get("draft").cloned();
    let picked = params.get("pickedSoFar").cloned();
    let change_id = super::change_send::change_id(params.get("changeId"));
    match request_page_changes(state, &id, note, draft, picked, change_id, true).await {
        Ok(payload) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, payload),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// Pre-auth `POST /visual/<id>/request-changes` called from the Live page's inline bottom-bar
/// drawer (plain-text JSON body, no CORS preflight, works on Desktop CEF, Mobile WebView
/// including v11.2.1+, GPUI Web tabs, Catch up, and Files view).
pub(crate) async fn submit_request_changes_http(
    state: Arc<AppState>,
    path: String,
    body: Body,
) -> RoutedResponse {
    let Some(id) = request_changes_page_id(&path).map(str::to_string) else {
        return json_page_reply(
            StatusCode::NOT_FOUND,
            json!({"ok": false, "error": "No such page."}),
        );
    };
    // The page's id is what lets this in, so nothing is read for a page that isn't there.
    if !super::store::page_exists(&state.paths.root_dir, &id) {
        // The one thing a deleted page can still ask for is to be made again (gone.rs).
        if super::gone::has_note(&state.paths.root_dir, &id) {
            let wants_it = to_bytes(body, 1024)
                .await
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|asked| asked["showAgain"] == true);
            if wants_it {
                return match super::gone::ask_again(&state, &id).await {
                    Ok(()) => json_page_reply(StatusCode::OK, json!({"ok": true})),
                    Err(error) => {
                        json_page_reply(StatusCode::CONFLICT, json!({"ok": false, "error": error}))
                    }
                };
            }
        }
        return json_page_reply(
            StatusCode::NOT_FOUND,
            json!({"ok": false, "error": "No such page."}),
        );
    }
    let Ok(bytes) = to_bytes(body, super::change_pictures::BODY_MAX_BYTES).await else {
        return json_page_reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"ok": false, "error": "The change request is too large."}),
        );
    };
    let mut parsed: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            return json_page_reply(
                StatusCode::BAD_REQUEST,
                json!({"ok": false, "error": "Invalid JSON body."}),
            );
        }
    };
    if parsed["discard"] == true {
        let up_to = parsed.get("at").and_then(Value::as_i64);
        super::change_send::discard(&state, id, up_to).await;
        return json_page_reply(StatusCode::OK, json!({"ok": true}));
    }
    let change_id = super::change_send::change_id(parsed.get("changeId"));
    let (worker, page_id, known) = (state.clone(), id.clone(), change_id.clone());
    let (parsed, complete) = tokio::task::spawn_blocking(move || {
        // Only for a page that can still take the request, as images.rs has it. One posted again
        // after a lost reply has its pictures already.
        let takes = read_record_shared(&worker.paths.root_dir, &page_id).is_some_and(|r| {
            !super::change_send::already_taken(&r, known.as_deref())
                && !super::questions::answered_in(&r)
                && r["sessionRef"]
                    .as_str()
                    .is_some_and(|chat| !chat.is_empty())
        });
        let complete = !takes || super::change_pictures::save(&worker, &mut parsed);
        (parsed, complete)
    })
    .await
    .unwrap_or((Value::Null, true));
    let note = parsed
        .get("note")
        .or_else(|| parsed.get("change"))
        .or_else(|| parsed.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let draft = parsed.get("draft").cloned();
    let picked = parsed.get("pickedSoFar").cloned();
    let sent_note = note.trim().to_string();
    match request_page_changes(&state, &id, note, draft, picked, change_id, complete).await {
        Ok(mut payload) => {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("ok".to_string(), json!(true));
            }
            json_page_reply(StatusCode::OK, payload)
        }
        Err(error) => {
            let status = match error.code {
                "notFound" => StatusCode::NOT_FOUND,
                "conflict" => StatusCode::CONFLICT,
                "badRequest" => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            // Whether the page has the words now, for an app that would otherwise show them itself.
            let kept = super::change_send::page_with_unsent(&state.paths.root_dir, &id, &sent_note)
                .is_some();
            json_page_reply(
                status,
                json!({"ok": false, "error": error.message, "kept": kept}),
            )
        }
    }
}

fn json_page_reply(status: StatusCode, body: Value) -> RoutedResponse {
    let response = (
        status,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body.to_string(),
    )
        .into_response();
    RoutedResponse {
        endpoint_path: None,
        response,
    }
}

async fn request_page_changes(
    state: &Arc<AppState>,
    id: &str,
    raw_note: String,
    incoming_draft: Option<Value>,
    incoming_picked: Option<Value>,
    change_id: Option<String>,
    has_its_pictures: bool,
) -> Result<Value, DomainStateError> {
    let note: String = raw_note
        .trim()
        .chars()
        .take(CHANGE_NOTE_MAX_CHARS)
        .collect();
    if note.is_empty() {
        return Err(DomainStateError::bad_request(
            "Write what you want the agent to change.",
        ));
    }

    let state_clone = state.clone();
    let id_clone = id.to_string();
    let note_clone = note.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        let prepared = prepare_change_request_sync(
            &state_clone,
            &id_clone,
            &note_clone,
            incoming_draft,
            incoming_picked,
            change_id.as_deref(),
            has_its_pictures,
        );
        if let Err(error) = &prepared {
            let dir = &state_clone.paths.root_dir;
            super::change_send::keep_refused(dir, &id_clone, &note_clone, &error.message);
        }
        prepared
    })
    .await
    .map_err(|_| DomainStateError {
        code: "internalError",
        message: "Could not send your change request.".to_string(),
    })??;

    // Saved with its job (change_send.rs), so the reply doesn't wait for the agent.
    if let Some(requested_at_ms) = prepared.start_job {
        super::change_send::start(state.clone(), id, requested_at_ms);
    }

    Ok(json!({
        "pageId": id,
        "updating": true,
        "requestedAtMs": prepared.requested_at_ms,
        "targetTitle": prepared.target.title,
        "targetState": prepared.target_state,
        "computerName": prepared.target.computer_name,
        "pickedCount": prepared.picked_count,
    }))
}

struct PreparedChangeRequest {
    target: PageTargetInfo,
    target_state: String,
    requested_at_ms: i64,
    picked_count: usize,
    /// The job to start (change_send.rs), or `None` for a request the page already took.
    start_job: Option<i64>,
}

fn prepare_change_request_sync(
    state: &AppState,
    id: &str,
    note: &str,
    incoming_draft: Option<Value>,
    incoming_picked: Option<Value>,
    change_id: Option<&str>,
    has_its_pictures: bool,
) -> Result<PreparedChangeRequest, DomainStateError> {
    let conflict = |message: &str| DomainStateError {
        code: "conflict",
        message: message.to_string(),
    };
    let dir = &state.paths.root_dir;
    let Some(mut existing) = read_record(dir, id) else {
        return Err(DomainStateError {
            code: "notFound",
            message: "No such page.".to_string(),
        });
    };
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|e| DomainStateError {
            code: "internalError",
            message: e.to_string(),
        })?;
    let target = resolve_page_target(&db, state.metadata.server_id.as_str(), &existing);
    // Posted again after a lost reply: it went out the first time, whatever the page did since.
    let taken = |record: &Value| {
        super::change_send::already_taken(record, change_id).then(|| {
            let request = &record["changeRequest"];
            PreparedChangeRequest {
                target: target.clone().unwrap_or_else(PageTargetInfo::closed),
                target_state: request["targetState"]
                    .as_str()
                    .unwrap_or("sent")
                    .to_string(),
                requested_at_ms: request["requestedAtMs"].as_i64().unwrap_or_else(now_ms),
                picked_count: 0,
                start_job: None,
            }
        })
    };
    if let Some(prepared) = taken(&existing) {
        return Ok(prepared);
    }
    if super::questions::answered_in(&existing) {
        return Err(conflict("This page is already answered."));
    }
    if !super::change_send::still_wanted(&existing) {
        return Err(conflict("This page was already replaced or withdrawn."));
    }
    let Some(target) = target.clone().filter(|t| t.can_ask_for_changes) else {
        return Err(conflict("The original chat is closed."));
    };
    // Never sent short of a picture without the reader knowing.
    if !has_its_pictures {
        return Err(conflict(
            "One of its pictures did not come through. Add it again.",
        ));
    }

    let target_state = match target.state.as_str() {
        "remote_offline" => "waiting_computer".to_string(),
        "asleep" | "finished_reopen" => "waking".to_string(),
        _ => "sent".to_string(),
    };
    let title = existing
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Live page")
        .to_string();
    let incoming_draft = incoming_draft.filter(Value::is_object);
    if let Some(draft) = &incoming_draft {
        existing["draft"] = draft.clone();
    }
    let picked_map = extract_picked_so_far(dir, id, &existing, incoming_picked);
    let picked_count = picked_map.len();
    let written = written_so_far(dir, id, &existing);
    let mut message = format_change_request_message(id, &title, note, &picked_map, &written);
    if let Some(named) = named_sections_line(dir, id, note) {
        message = message.replacen("\nPublish the new version with: ", &named, 1);
    }
    let req_ms = now_ms();
    let req_iso = now_rfc3339();
    let mut cleared_unsent = None;
    let updated = update_record(dir, id, |record| {
        if !super::change_send::still_wanted(record)
            || super::change_send::already_taken(record, change_id)
        {
            return None;
        }
        // Preserve/update the user's draft on disk so `draft_carry` carries picks onto the
        // replacement page when the agent runs `ghostex show --replaces <id>`.
        if let Some(draft) = incoming_draft {
            record["draft"] = draft;
            record["draftEditedAt"] = json!(req_ms);
        }
        record["changeRequest"] = json!({
            "note": note,
            "requestedAt": req_iso,
            "requestedAtMs": req_ms,
            "targetRef": target.target_ref(),
            "targetTitle": target.title,
            "targetState": target_state,
            "computerName": target.computer_name,
        });
        cleared_unsent = super::change_send::add_job(record, req_ms, change_id, note, message);
        Some(record.clone())
    });
    let Some(updated) = updated else {
        // Two posts of one request at the same moment: the other one took it.
        return read_record(dir, id)
            .and_then(|record| taken(&record))
            .ok_or_else(|| conflict("Could not record the change request on this page."));
    };
    if let Some(words) = cleared_unsent.as_ref() {
        super::change_send::clear_unsent_notices(state, id, words);
    }
    note_active_change_request(dir, id, req_ms);
    crate::achievements::note(state, "second-draft");

    // Move coordinator work item back to In progress and note an Updating coming page.
    let chats = chats_for_page(&db, id, &updated);
    for (project_id, session_id) in &chats {
        let key = (project_id.clone(), session_id.clone());
        if crate::coordinators::read_coordinator(&db, project_id, session_id)
            .ok()
            .flatten()
            .is_some()
        {
            crate::coordinators::resume_item_for_page_update(&db, &key, id);
            let builder = (target.project_id.clone(), target.session_id.clone());
            let builder_server = (target.server_id != state.metadata.server_id.as_str())
                .then_some(target.server_id.as_str());
            let _ = crate::coordinators::add_coming_page(
                &db,
                &key,
                builder_server,
                &builder,
                &title,
                note,
                "updating",
            );
        }
    }
    bump_and_emit_chats(state, &chats);

    Ok(PreparedChangeRequest {
        target,
        target_state,
        requested_at_ms: req_ms,
        picked_count,
        start_job: Some(req_ms),
    })
}

fn extract_picked_so_far(
    state_dir: &Path,
    id: &str,
    record: &Value,
    incoming_picked: Option<Value>,
) -> Map<String, Value> {
    if let Some(Value::Object(map)) = incoming_picked {
        let mut clean = Map::new();
        for (k, v) in map {
            if !is_empty_pick(&v) {
                clean.insert(k, v);
            }
        }
        return clean;
    }
    let Some(kit) = record.pointer("/draft/kit").and_then(Value::as_object) else {
        return Map::new();
    };
    let questions = super::questions::stored_page_questions(state_dir, id);
    let mut clean = Map::new();
    for (k, v) in kit {
        if k == "seen"
            || is_empty_pick(v)
            || is_written_key(
                k,
                questions.as_deref().map(Vec::as_slice).unwrap_or_default(),
            )
        {
            continue;
        }
        // Prefer the question's tag when available, matching the options page wire example.
        let key = questions
            .as_deref()
            .and_then(|qs| qs.iter().find(|q| q.key == *k))
            .and_then(|q| (!q.tag.is_empty()).then(|| q.tag.clone()))
            .unwrap_or_else(|| k.clone());
        clean.insert(key, v.clone());
    }
    clean
}

/// What the reader wrote on the page besides its picks: the notes under questions and choices (with
/// the pictures in them) and the closing notes, by the tag of their question where they have one.
/// `picked so far` holds none of it, so the agent would never read it.
fn written_so_far(state_dir: &Path, id: &str, record: &Value) -> Map<String, Value> {
    let Some(kit) = record["draft"]["kit"].as_object() else {
        return Map::new();
    };
    let questions = super::questions::stored_page_questions(state_dir, id).unwrap_or_default();
    kit.iter()
        .filter(|(key, value)| {
            value.as_str().is_some_and(|text| !text.trim().is_empty())
                && is_written_key(key, &questions)
        })
        .map(|(key, value)| {
            let named = questions
                .iter()
                .filter(|question| !question.tag.is_empty())
                .find_map(|question| {
                    let rest = key.strip_prefix(question.key.as_str())?;
                    (rest == NOTE_ENDING || rest.starts_with(" \u{b7} "))
                        .then(|| format!("{}{rest}", question.tag))
                });
            (named.unwrap_or_else(|| key.clone()), value.clone())
        })
        .collect()
}

/// Whether a key of the page's draft holds a note and not a question's answer.
fn is_written_key(key: &str, questions: &[super::questions::PageQuestion]) -> bool {
    (key.ends_with(NOTE_ENDING) || key.starts_with(CLOSING_NOTES))
        && !questions.iter().any(|question| question.key == key)
}

fn is_empty_pick(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => {
            let t = s.trim();
            t.is_empty() || t == ghostex_gx_visual::questions::SKIPPED
        }
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

fn escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// How many section numbers of one change request are explained to the agent.
const NAMED_SECTIONS_MAX: usize = 20;

/// What the section numbers in the reader's words stand for on this page ("make 2.4 smaller"), as a
/// line of the message, ahead of the one that says how to publish the new version.
fn named_sections_line(dir: &std::path::Path, id: &str, note: &str) -> Option<String> {
    let html = super::store::read_page(dir, id)?;
    let numbers = super::section_numbers(&String::from_utf8_lossy(&html));
    let named: Vec<String> = super::section_numbers::named_in(note, &numbers)
        .into_iter()
        .take(NAMED_SECTIONS_MAX)
        .map(super::SectionNumber::line)
        .collect();
    (!named.is_empty()).then(|| {
        format!(
            "\nOn this page: {}.\nPublish the new version with: ",
            named.join("; ").replace('<', "&lt;")
        )
    })
}

fn format_change_request_message(
    id: &str,
    title: &str,
    note: &str,
    picked: &Map<String, Value>,
    written: &Map<String, Value>,
) -> String {
    let mut body = Map::new();
    body.insert("change".to_string(), json!(note));
    if !picked.is_empty() {
        body.insert("picked so far".to_string(), Value::Object(picked.clone()));
    }
    if !written.is_empty() {
        body.insert("notes so far".to_string(), Value::Object(written.clone()));
    }
    let payload = serde_json::to_string_pretty(&Value::Object(body)).unwrap_or_default();
    let keep_line = if picked.is_empty() {
        ""
    } else {
        "\nKeep the picks above where the new page asks the same question."
    };
    format!(
        "<ghostex-page-change page=\"{id}\" title=\"{}\">\n{payload}\nPublish the new version with: ghostex show <file.html> --replaces {id}{keep_line}\nThe page waits on you until then. In your reply, say what became of each thing they asked for, and leave none out.\n</ghostex-page-change>",
        escape_attr(title),
    )
}

pub(super) async fn deliver_change_once(
    state: &Arc<AppState>,
    id: &str,
    page_title: &str,
    target: &PageTargetInfo,
    message: &str,
    requested_at_ms: i64,
) -> Result<(), String> {
    let request_id = format!("{CHANGE_DELIVERY_PREFIX}{id}-{requested_at_ms}");
    if target.server_id != state.metadata.server_id.as_str() {
        return crate::server::deliver_remote_page_answers(
            &target.server_id,
            &target.project_id,
            &target.session_id,
            message.to_string(),
            &request_id,
            true,
        )
        .await
        .map_err(|reason| reason.replace("your answers", "your change request"));
    }

    let thread_key = (target.project_id.clone(), target.session_id.clone());
    let reopen_plan = if target.is_thread_direct && !target.is_lead {
        crate::session_chat_send::plan_page_answer_reopen(state, &thread_key, now_ms()).await
    } else {
        None
    };

    let (error, _) = super::answers::deliver_message(
        state,
        target.project_id.clone(),
        target.session_id.clone(),
        message.to_string(),
        request_id.clone(),
        true,
        false,
    )
    .await;
    if let Some(error) = error {
        return Err(super::delivery::plain_reason_for(
            &error,
            "your change request",
        ));
    }

    if let Some(plan) = reopen_plan {
        let reopened = crate::session_chat_send::apply_page_answer_reopen(
            state,
            plan,
            message.to_string(),
            request_id,
        )
        .await;
        if let Some(coord) = target.coordinator.clone() {
            let state_clone = state.clone();
            let page_title = page_title.to_string();
            let worker_title = target.title.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = crate::storage::open_gxserver_database(&state_clone.paths) {
                    let reopened_note = if reopened { ", which it reopened" } else { "" };
                    crate::coordinators::record_coordinator_digest(
                        &db,
                        &coord,
                        &format!(
                            "User asked for changes on Live page \"{page_title}\" (sent straight to thread \"{worker_title}\"{reopened_note})"
                        ),
                    );
                }
            })
            .await;
        }
    } else if target.is_thread_direct && !target.is_lead {
        if let Some(coord) = target.coordinator.clone() {
            let state_clone = state.clone();
            let page_title = page_title.to_string();
            let worker_title = target.title.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = crate::storage::open_gxserver_database(&state_clone.paths) {
                    crate::coordinators::record_coordinator_digest(
                        &db,
                        &coord,
                        &format!(
                            "User asked for changes on Live page \"{page_title}\" (sent straight to thread \"{worker_title}\")"
                        ),
                    );
                }
            })
            .await;
        }
    }

    Ok(())
}

/// Whether the agent works now, its subagents included. Not one that sleeps or crashed with
/// "working" still on its record, nor one that only left a command running in the background.
fn is_at_work(session: &Value) -> bool {
    let id = |key: &str| session[key].as_str().unwrap_or_default();
    let now = now_rfc3339();
    crate::presentation::effective_lifecycle_state(session) == "running"
        && crate::session_self_heal::attention_detail(id("projectId"), id("sessionId")).is_none()
        && crate::presentation::presentation_activity(session, &now) == "working"
        && !crate::presentation::working_only_in_background(session, &now)
}

/// When the agent last began or ended a turn (epoch ms), 0 when nothing says.
fn last_worked_ms(session: &Value) -> i64 {
    [
        "/lastActiveAt",
        "/runtimeSettings/agentActivity/lastMeaningfulActivityAt",
    ]
    .into_iter()
    .filter_map(|at| session.pointer(at)?.as_str())
    .filter_map(crate::session_status::parse_iso_ms)
    .max()
    .unwrap_or(0)
}

/// How long the agent may rest without a new version before the page waits on the user again.
const CHANGE_FORGOTTEN_AFTER_MS: i64 = 60 * 60_000;

/// How often a pass notes on the request that its agent is at work (`workedAtMs`): the end of a
/// subagent, or of a turn cut off by sleep, leaves no time on the session.
const CHANGE_WORK_NOTED_EVERY_MS: i64 = 5 * 60_000;

/// Brings a page back to the user whose agent has rested for an hour since they asked for changes
/// and published no new version. Runs with the session lifecycle sweep.
///
/// CDXC:LivePages 2026-12-30 WHY:
/// The page stays with the agent until the new version is there, whatever else the agent finishes meanwhile. The end of any turn used to bring it back, also of one that ended before the agent had read the request, so the user was asked again while the agent was at work on their change, and wrote it twice. An agent that has not worked for an hour has forgotten the request.
///
/// Uses the in-memory active `changeRequest` index, so a pass does zero directory walks and zero
/// file reads when no change request is active (the common case).
pub(crate) fn return_forgotten_change_requests(state: &AppState) {
    let dir = &state.paths.root_dir;
    let candidates = active_change_request_candidates(dir);
    if candidates.is_empty() {
        return;
    }
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let here = format!("{}:", state.metadata.server_id);
    let forgotten_after = crate::coordinators::test_scaled(CHANGE_FORGOTTEN_AFTER_MS);
    let noted_every = crate::coordinators::test_scaled(CHANGE_WORK_NOTED_EVERY_MS);
    let now = now_ms();
    let mut cleared_chats: Vec<(String, String)> = Vec::new();
    for (stem, tracked_ms) in candidates {
        let record = match read_record_shared_checked(dir, &stem) {
            RecordRead::Found(record) => record,
            RecordRead::Missing => {
                forget_active_change_request(dir, &stem, Some(tracked_ms));
                continue;
            }
            RecordRead::ReadFailed => continue,
        };
        let Some(cr) = record.get("changeRequest").and_then(Value::as_object) else {
            forget_active_change_request(dir, &stem, Some(tracked_ms));
            continue;
        };
        if cr.get("targetState").and_then(Value::as_str) == Some("waiting_computer") {
            continue;
        }
        let req_ms = cr.get("requestedAtMs").and_then(Value::as_i64).unwrap_or(0);
        if req_ms <= 0 {
            continue;
        }
        let target = cr
            .get("targetRef")
            .and_then(Value::as_str)
            .filter(|reference| reference.starts_with(&here))
            .map(crate::agent_hooks::probing::parse_global_session_ref);
        let Some((Some(project_id), Some(session_id))) = target else {
            continue;
        };
        let Ok(session) = repo.get_session(&project_id, &session_id) else {
            continue;
        };
        let worked_ms = cr.get("workedAtMs").and_then(Value::as_i64).unwrap_or(0);
        if session.as_ref().is_some_and(is_at_work) {
            if now >= worked_ms + noted_every {
                update_record(dir, &stem, |rec| {
                    let request = rec.get_mut("changeRequest")?;
                    if request["requestedAtMs"].as_i64() != Some(req_ms) {
                        return None;
                    }
                    request["workedAtMs"] = json!(now);
                    Some(())
                });
            }
            continue;
        }
        let rests_since = session
            .map_or(0, |session| last_worked_ms(&session))
            .max(worked_ms)
            .max(req_ms);
        if now < rests_since + forgotten_after {
            continue;
        }
        // It has not been told of this one yet.
        if super::change_send::is_on_its_way(&record, req_ms) {
            continue;
        }
        let cleared = update_record(dir, &stem, |rec| {
            let current_req = rec
                .pointer("/changeRequest/requestedAtMs")
                .and_then(Value::as_i64);
            if current_req != Some(req_ms) {
                return None;
            }
            rec.as_object_mut()?.remove("changeRequest");
            // The page was asked for changes, but an open tab sends the same words with the same id
            // again, and they must go out this time.
            rec["changeIds"] = json!([req_ms.to_string()]);
            Some(rec.clone())
        });
        if let Some(rec) = cleared {
            forget_active_change_request(dir, &stem, Some(req_ms));
            let title = rec
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Live page");
            for chat in chats_for_page(&db, &stem, &rec) {
                crate::coordinators::drop_page_update(&db, &chat, title);
                if !cleared_chats.contains(&chat) {
                    cleared_chats.push(chat);
                }
            }
        }
    }
    if !cleared_chats.is_empty() {
        bump_and_emit_chats(state, &cleared_chats);
    }
}

/// Strips `<ghostex-page-change>...</ghostex-page-change>` and
/// `<ghostex-page-withdrawn>...</ghostex-page-withdrawn>` envelopes from `text` so coordinator
/// request tracking does not record them as raw user requests (`R<n>`).
pub(crate) fn strip_page_action_envelopes(text: &str) -> String {
    let mut out = strip_tag_block(text, "<ghostex-page-change", "</ghostex-page-change>");
    out = strip_tag_block(&out, "<ghostex-page-withdrawn", "</ghostex-page-withdrawn>");
    strip_tag_block(&out, "<ghostex-page-card", "</ghostex-page-card>")
}

fn strip_tag_block(text: &str, open: &str, close: &str) -> String {
    if !text.contains(open) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(open) {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        match after.find(close) {
            Some(end) => rest = &after[end + close.len()..],
            None => {
                out.push_str(after);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_request_delivers_full_tag_to_agent_and_unwraps_cleanly_for_ui_and_notifications() {
        let id = "0123456789abcdef0123456789abcdef";
        let mut picked = Map::new();
        picked.insert("Q1".to_string(), json!("Option A"));
        let wire = format_change_request_message(
            id,
            "Pricing & Plans",
            "Make option B clearer and add annual pricing",
            &picked,
            &Map::new(),
        );
        // Agent still receives the full tag, JSON picks, and exact --replaces command.
        assert!(wire.starts_with("<ghostex-page-change page=\"0123456789abcdef0123456789abcdef\" title=\"Pricing &amp; Plans\">"));
        assert!(wire.contains("\"picked so far\""));
        assert!(
            wire.contains("ghostex show <file.html> --replaces 0123456789abcdef0123456789abcdef")
        );
        assert!(wire.ends_with("</ghostex-page-change>"));

        // Chat core parses it cleanly into user words + quiet page chip.
        let parsed = ghostex_gx_chat_core::transcript::page_change::parse_page_change(&wire)
            .expect("parsed by gx-chat-core");
        assert_eq!(parsed.page_id, id);
        assert_eq!(parsed.title, "Pricing & Plans");
        assert_eq!(parsed.note, "Make option B clearer and add annual pricing");
        assert_eq!(parsed.picked_count, 1);

        // Notification body shows user words + page name with zero raw tags.
        let notif = crate::notification_feed::store::bounded_notification_body(&wire);
        assert!(!notif.contains("<ghostex-page-change"));
        assert_eq!(
            notif,
            "Make option B clearer and add annual pricing \u{b7} Changes to \u{201c}Pricing & Plans\u{201d}"
        );
    }
}
