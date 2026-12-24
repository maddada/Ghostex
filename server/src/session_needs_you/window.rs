//! Waiting-window bindings for `ghostex needs-you add --window <id or app>`:
//! resolves the HTTP `--window` selector before entering the domain write, keeps
//! `notification_feed::screen_target::STORE` aligned from the single choke-points of
//! `NeedsYouRecord` (`api::changed`) and coordinator work items (`work::write_work_item` /
//! `delete_work_item`), and clears closed or mismatched windows from open to-dos and asks.

use std::sync::{Arc, Mutex, Weak};

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::store::{self, NeedsYouRecord};
use crate::domain::DomainRepository;
use crate::notification_feed::screen_target::{self, ScreenTarget, SyncResult};
use crate::security::Principal;
use crate::server::AppState;

static LIVE_STATE: Mutex<Option<Weak<AppState>>> = Mutex::new(None);

/// Registers the running server's [`AppState`] so coordinator work-item writes that only hold
/// `&rusqlite::Connection` can broadcast `notificationFeedChanged` when window targets move.
pub(crate) fn register_live_state(state: Arc<AppState>) {
    *LIVE_STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::downgrade(&state));
}

fn live_state() -> Option<Arc<AppState>> {
    LIVE_STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(Weak::upgrade)
}

/// Wire JSON snippet attached to `needs-you add` / `needs-you list` replies for a waiting window.
pub(crate) fn item_window_json(target: &ScreenTarget) -> Option<Value> {
    let window_id = target.window_id?;
    Some(json!({
        "windowId": window_id,
        "displayId": target.display_id,
        "appName": target.app_name,
    }))
}

/// Resolves an optional `--window <id or app>` parameter on `/api/sessionNeedsYou` (`op: "add"`)
/// before entering the blocking domain handler, enforcing `require_writer` first.
pub(crate) async fn resolve_http_window_for_request(
    state: &AppState,
    caller: &Principal,
    body_json: &Value,
) -> Result<Option<ScreenTarget>, (StatusCode, &'static str, String)> {
    let Ok(rpc_params) = crate::domain::read_domain_rpc_params(body_json) else {
        return Ok(None);
    };
    let op = rpc_params
        .get("op")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if op != "add" {
        return Ok(None);
    }
    let Some(window_selector) = rpc_params
        .get("window")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let project_id = rpc_params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let session_id = rpc_params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if project_id.is_empty() || session_id.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "badRequest",
            "projectId and sessionId are required.".to_string(),
        ));
    }
    if let Err(err) = super::require_writer(caller, project_id, session_id) {
        return Err((StatusCode::FORBIDDEN, err.code, err.message));
    }
    crate::remote_screen::windows::resolve_waiting_window(&state.paths, &window_selector)
        .await
        .map(Some)
        .map_err(|message| (StatusCode::BAD_REQUEST, "badRequest", message))
}

/// Collects every currently active (open, non-snoozed, verified, identity-pinned) waiting-window
/// target for `(project_id, session_id)` across both `NeedsYouRecord` and `coordinator_work_items`,
/// ordered oldest-to-newest by `asked_at`.
fn collect_active_window_targets(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    record_override: Option<&NeedsYouRecord>,
) -> Vec<(String, String, ScreenTarget)> {
    let mut entries: Vec<(String, String, ScreenTarget)> = Vec::new();
    if let Some(record) = record_override {
        entries.extend(record.open_window_targets());
    } else if let Ok(Some(session)) =
        DomainRepository::new(db, "").get_session(project_id, session_id)
    {
        entries.extend(NeedsYouRecord::of(&session).open_window_targets());
    }
    let key = (project_id.to_string(), session_id.to_string());
    entries.extend(crate::coordinators::open_window_targets(db, &key));
    entries.retain(|(_, _, target)| {
        target.verified && target.window_id.is_some() && target.has_identity_pin()
    });
    entries.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    entries
}

/// Newest open, non-snoozed, identity-pinned waiting-window target `(tag, target)` across both
/// `NeedsYouRecord` and `coordinator_work_items`, used when recording an attention notification.
pub(crate) fn latest_active_window_target(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> Option<(Option<String>, ScreenTarget)> {
    let record = NeedsYouRecord::of(session);
    collect_active_window_targets(db, project_id, session_id, Some(&record))
        .pop()
        .map(|(_, tag, target)| ((!tag.is_empty()).then_some(tag), target))
}

fn sync_store_from_active(
    db: &rusqlite::Connection,
    session_id: &str,
    entries: Vec<(String, String, ScreenTarget)>,
) -> SyncResult {
    let active: Vec<(Option<String>, ScreenTarget)> = entries
        .into_iter()
        .map(|(_, tag, target)| ((!tag.is_empty()).then_some(tag), target))
        .collect();
    let latest = active.last().cloned();
    screen_target::sync_session_targets(db, session_id, &active, latest)
}

/// Synchronizes `screen_target::STORE` from the single choke-point `session_needs_you::api::changed`
/// so every `NeedsYouRecord` mutation (add, settle, dismiss, snooze, unsnooze, restore, withdraw,
/// chat-pill answer, close cleanup) keeps the feed target accurate.
pub(crate) fn sync_after_needs_you_change(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    record: &NeedsYouRecord,
) -> SyncResult {
    let entries = collect_active_window_targets(db, project_id, session_id, Some(record));
    let result = sync_store_from_active(db, session_id, entries);
    if result.changed {
        crate::notification_feed::broadcast_notification_feed_changed(state);
    }
    result
}

/// Synchronizes `screen_target::STORE` from the single choke-point `coordinators::work::write_work_item`
/// / `delete_work_item` so every coordinator work-ask mutation (thread add, board answer/reply/cancel/
/// snooze/unsnooze, CLI done/drop/restore/settle, chat-pill reply, withdraw) clears or refreshes
/// per-to-do window ties without wiping sibling workers' open ties.
pub(crate) fn sync_after_work_item_write(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> SyncResult {
    let entries = collect_active_window_targets(db, project_id, session_id, None);
    let result = sync_store_from_active(db, session_id, entries);
    if result.changed {
        if let Some(state) = live_state() {
            crate::notification_feed::broadcast_notification_feed_changed(&state);
        }
    }
    result
}

/// Ensures an idle non-thread session raises an immediate attention notification when a `--window`
/// to-do was just added and no unread notification row existed yet to attach it to.
#[allow(clippy::too_many_arguments)]
pub(crate) fn maybe_notify_waiting_after_add(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    title: &str,
    sync: SyncResult,
    raise_now: bool,
) {
    if raise_now && !sync.has_unread_notification {
        let body = format!("{}: {title}", super::INBOX_FULL_NAME);
        crate::session_chat_open_questions::notify_waiting(
            state, db, repository, project_id, session_id, &body, true,
        );
    }
}

/// Drops a closed, mismatched, or newly protected `window_id` from any open to-dos and coordinator
/// work-item asks on `session_id`, refreshing `screen_target::STORE` to any remaining open window.
pub(crate) fn clear_closed_window_target(state: &AppState, session_id: &str, window_id: u32) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let project_id: Option<String> = db
        .query_row(
            "SELECT projectId FROM sessions WHERE sessionId = ?1 LIMIT 1",
            rusqlite::params![session_id],
            |row| row.get(0),
        )
        .ok();
    let Some(project_id) = project_id else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    {
        let _lock = store::write_lock();
        if let Ok(Some(fresh)) = repository.get_session(&project_id, session_id) {
            let mut record = NeedsYouRecord::of(&fresh);
            if record.clear_window_target(window_id)
                && store::write(&db, &project_id, session_id, &record).is_ok()
            {
                super::api::changed(state, &db, &repository, &project_id, session_id, &record);
            }
        }
    }
    let key = (project_id.clone(), session_id.to_string());
    if crate::coordinators::clear_window_target_for_coordinator(&db, &key, window_id) {
        let res = sync_after_work_item_write(&db, &project_id, session_id);
        if res.changed {
            crate::notification_feed::broadcast_notification_feed_changed(state);
        }
        for (pid, sid) in crate::coordinators::refresh_coordinator_panels(&db, &repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
    }
}

/// Drops `window_id` from `screen_target::STORE` and clears it asynchronously from every affected
/// session's stored to-dos and coordinator asks, broadcasting `notificationFeedChanged` when dropped.
pub(crate) fn drop_and_clear_closed_window(state: &AppState, window_id: u32) {
    let affected = screen_target::drop_window_target(window_id);
    if affected.is_empty() {
        return;
    }
    crate::notification_feed::broadcast_notification_feed_changed(state);
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        for sid in affected {
            clear_closed_window_target(&state, &sid, window_id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map};

    fn pinned_window(window_id: u32, pid: u32, app: &str, bundle: &str) -> ScreenTarget {
        ScreenTarget {
            reason: screen_target::REASON_WAITING_WINDOW.to_string(),
            window_id: Some(window_id),
            display_id: Some(1),
            app_name: Some(app.to_string()),
            bundle_id: Some(bundle.to_string()),
            pid: Some(pid),
            verified: true,
            mode: Some("windowOnly".to_string()),
            has_typed_approval: false,
        }
    }

    fn setup_session(
        db: &rusqlite::Connection,
        server_id: &str,
        root: &std::path::Path,
        title: &str,
    ) -> (String, String) {
        let repo = DomainRepository::new(db, server_id);
        let p_params = json!({
            "name": format!("Proj-{title}"),
            "path": root.to_string_lossy().to_string(),
        })
        .as_object()
        .unwrap()
        .clone();
        let proj = repo.create_project(&p_params).unwrap();
        let pid = proj["projectId"].as_str().unwrap().to_string();
        let s_params = json!({
            "projectId": pid,
            "title": title,
        })
        .as_object()
        .unwrap()
        .clone();
        let sess = repo.create_session(&s_params, false).unwrap();
        let sid = sess["sessionId"].as_str().unwrap().to_string();
        (pid, sid)
    }

    #[test]
    fn regular_session_snooze_unsnooze_cancel_and_restore_sync_window_target() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let state = crate::server::tests::helpers::test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let (pid, sid) = setup_session(&db, state.metadata.server_id.as_str(), temp.path(), "Solo");

        // Mark session working so add does not attempt live push delivery.
        db.execute(
            "UPDATE sessions SET lifecycleState = 'running', runtimeSettingsJson = ?1 WHERE sessionId = ?2",
            rusqlite::params![json!({ "agentActivity": { "activity": "working" } }).to_string(), sid],
        )
        .unwrap();

        let owner = Principal::Owner {
            device_id: "owner-mac".into(),
        };
        let mut add_params = Map::new();
        add_params.insert("projectId".into(), json!(pid));
        add_params.insert("sessionId".into(), json!(sid));
        add_params.insert("op".into(), json!("add"));
        add_params.insert("title".into(), json!("Click Allow in Safari"));
        let added = super::super::handle_needs_you_request_with_window(
            &state,
            &owner,
            &db,
            &repo,
            &add_params,
            Some(pinned_window(301, 501, "Safari", "com.apple.Safari")),
        )
        .unwrap();
        let tag = added["tag"].as_str().unwrap().to_string();
        assert!(screen_target::has_window_target_for_session(&sid));

        // Record a notification row tied to this to-do.
        screen_target::record_target_with_tag(
            "notif-solo-301",
            &sid,
            Some(tag.clone()),
            pinned_window(301, 501, "Safari", "com.apple.Safari"),
        );
        assert_eq!(
            screen_target::target_for_notification("notif-solo-301").and_then(|t| t.window_id),
            Some(301)
        );

        // Snooze clears the window target from STORE.
        let mut board_params = Map::new();
        board_params.insert("projectId".into(), json!(pid));
        board_params.insert("sessionId".into(), json!(sid));
        board_params.insert("item".into(), json!(tag));
        board_params.insert("op".into(), json!("snooze"));
        board_params.insert("hours".into(), json!(2));
        super::super::route_board_answer(
            &state,
            "/api/coordinatorBoard",
            &db,
            &repo,
            &board_params,
            true,
        )
        .unwrap();
        assert!(
            !screen_target::has_window_target_for_session(&sid),
            "snoozing must clear window target"
        );
        assert!(screen_target::target_for_notification("notif-solo-301").is_none());

        // Unsnooze restores the window target in STORE.
        board_params.insert("op".into(), json!("unsnooze"));
        super::super::route_board_answer(
            &state,
            "/api/coordinatorBoard",
            &db,
            &repo,
            &board_params,
            true,
        )
        .unwrap();
        assert!(
            screen_target::has_window_target_for_session(&sid),
            "unsnoozing must restore window target"
        );

        // Dismiss (cancel) clears the window target.
        board_params.insert("op".into(), json!("cancel"));
        super::super::route_board_answer(
            &state,
            "/api/coordinatorBoard",
            &db,
            &repo,
            &board_params,
            true,
        )
        .unwrap();
        assert!(
            !screen_target::has_window_target_for_session(&sid),
            "dismissing must clear window target"
        );

        // Restore brings the window target back.
        board_params.insert("op".into(), json!("restore"));
        super::super::route_board_answer(
            &state,
            "/api/coordinatorBoard",
            &db,
            &repo,
            &board_params,
            true,
        )
        .unwrap();
        assert!(
            screen_target::has_window_target_for_session(&sid),
            "restoring must bring back the window target"
        );

        screen_target::clear_for_session(&sid);
    }

    #[test]
    fn coordinator_board_answer_cancel_snooze_and_sibling_worker_isolation() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let state = crate::server::tests::helpers::test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let (pid, coord_sid) =
            setup_session(&db, state.metadata.server_id.as_str(), temp.path(), "Coord");

        // Create two worker sessions in the same project linked under Coord.
        let worker_a_sid = repo
            .create_session(
                json!({ "projectId": pid, "title": "WorkerA" })
                    .as_object()
                    .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        let worker_b_sid = repo
            .create_session(
                json!({ "projectId": pid, "title": "WorkerB" })
                    .as_object()
                    .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        let coord_key = (pid.clone(), coord_sid.clone());
        crate::coordinators::insert_coordinator(&db, &pid, &coord_sid, "Test goal", "").unwrap();
        crate::coordinators::link_thread(&db, &pid, &worker_a_sid, &pid, &coord_sid, "Worker A")
            .unwrap();
        crate::coordinators::link_thread(&db, &pid, &worker_b_sid, &pid, &coord_sid, "Worker B")
            .unwrap();

        let owner = Principal::Owner {
            device_id: "owner-mac".into(),
        };

        // Worker A adds --window 401 (Safari).
        let mut add_a = Map::new();
        add_a.insert("projectId".into(), json!(pid));
        add_a.insert("sessionId".into(), json!(worker_a_sid));
        add_a.insert("op".into(), json!("add"));
        add_a.insert("title".into(), json!("Sign in on Safari"));
        let res_a = super::super::handle_needs_you_request_with_window(
            &state,
            &owner,
            &db,
            &repo,
            &add_a,
            Some(pinned_window(401, 601, "Safari", "com.apple.Safari")),
        )
        .unwrap();
        let tag_a = res_a["tag"].as_str().unwrap().to_string();
        let item_a = res_a["item"].as_str().unwrap().to_string();
        screen_target::record_target_with_tag(
            "notif-coord-a",
            &coord_sid,
            Some(tag_a.clone()),
            pinned_window(401, 601, "Safari", "com.apple.Safari"),
        );

        // Worker B adds --window 402 (TextEdit).
        let mut add_b = Map::new();
        add_b.insert("projectId".into(), json!(pid));
        add_b.insert("sessionId".into(), json!(worker_b_sid));
        add_b.insert("op".into(), json!("add"));
        add_b.insert("title".into(), json!("Save document in TextEdit"));
        let res_b = super::super::handle_needs_you_request_with_window(
            &state,
            &owner,
            &db,
            &repo,
            &add_b,
            Some(pinned_window(402, 602, "TextEdit", "com.apple.TextEdit")),
        )
        .unwrap();
        let tag_b = res_b["tag"].as_str().unwrap().to_string();
        let item_b = res_b["item"].as_str().unwrap().to_string();
        screen_target::record_target_with_tag(
            "notif-coord-b",
            &coord_sid,
            Some(tag_b.clone()),
            pinned_window(402, 602, "TextEdit", "com.apple.TextEdit"),
        );

        // Both notification targets coexist cleanly!
        assert_eq!(
            screen_target::target_for_notification("notif-coord-a").and_then(|t| t.window_id),
            Some(401)
        );
        assert_eq!(
            screen_target::target_for_notification("notif-coord-b").and_then(|t| t.window_id),
            Some(402)
        );

        // Worker A finishes its to-do via CLI (`needs-you done`): ONLY Worker A's tie clears,
        // Worker B's tie and notification stay intact!
        let mut done_a = Map::new();
        done_a.insert("projectId".into(), json!(pid));
        done_a.insert("sessionId".into(), json!(worker_a_sid));
        done_a.insert("op".into(), json!("done"));
        done_a.insert("tag".into(), json!(tag_a));
        super::super::handle_needs_you_request_with_window(
            &state, &owner, &db, &repo, &done_a, None,
        )
        .unwrap();
        assert!(
            screen_target::target_for_notification("notif-coord-a").is_none(),
            "settled Worker A notification target must be dropped"
        );
        assert_eq!(
            screen_target::target_for_notification("notif-coord-b").and_then(|t| t.window_id),
            Some(402),
            "sibling Worker B notification target must remain alive"
        );
        assert!(screen_target::has_window_target_for_session(&coord_sid));
        let _ = item_a;

        // Snooze Worker B's ask on the coordinator board -> clears active target.
        let mut snooze_b = Map::new();
        snooze_b.insert("op".into(), json!("snooze"));
        snooze_b.insert("item".into(), json!(item_b));
        snooze_b.insert("ask".into(), json!(tag_b));
        snooze_b.insert("hours".into(), json!(1));
        crate::coordinators::handle_board_request(&db, &coord_key, &[], &snooze_b).unwrap();
        assert!(
            !screen_target::has_window_target_for_session(&coord_sid),
            "snoozing coordinator board ask must clear active target"
        );

        // Unsnooze Worker B's ask on the coordinator board -> restores active target.
        let mut unsnooze_b = Map::new();
        unsnooze_b.insert("op".into(), json!("unsnooze"));
        unsnooze_b.insert("item".into(), json!(item_b));
        unsnooze_b.insert("ask".into(), json!(tag_b));
        crate::coordinators::handle_board_request(&db, &coord_key, &[], &unsnooze_b).unwrap();
        assert!(
            screen_target::has_window_target_for_session(&coord_sid),
            "unsnoozing coordinator board ask must restore active target"
        );

        // Answer Worker B's ask on the coordinator board (`op: "answer"`, `"Done"`) -> clears
        // the coordinator target completely so later notifications do not point at 402!
        let mut answer_b = Map::new();
        answer_b.insert("op".into(), json!("answer"));
        answer_b.insert("item".into(), json!(item_b));
        answer_b.insert("ask".into(), json!(tag_b));
        answer_b.insert("answer".into(), json!("Done"));
        crate::coordinators::handle_board_request(&db, &coord_key, &[], &answer_b).unwrap();
        assert!(
            !screen_target::has_window_target_for_session(&coord_sid),
            "answering worker ask from coordinator board must clear coordinator window target"
        );
        assert!(screen_target::target_for_session(&coord_sid).is_none());

        // Worker A adds a third --window ask (403); cancelling it from coordinator board clears it.
        let mut add_c = Map::new();
        add_c.insert("projectId".into(), json!(pid));
        add_c.insert("sessionId".into(), json!(worker_a_sid));
        add_c.insert("op".into(), json!("add"));
        add_c.insert("title".into(), json!("Approve dialog in Finder"));
        let res_c = super::super::handle_needs_you_request_with_window(
            &state,
            &owner,
            &db,
            &repo,
            &add_c,
            Some(pinned_window(403, 603, "Finder", "com.apple.finder")),
        )
        .unwrap();
        let tag_c = res_c["tag"].as_str().unwrap().to_string();
        let item_c = res_c["item"].as_str().unwrap().to_string();
        assert!(screen_target::has_window_target_for_session(&coord_sid));

        let mut cancel_c = Map::new();
        cancel_c.insert("op".into(), json!("cancel"));
        cancel_c.insert("item".into(), json!(item_c));
        cancel_c.insert("ask".into(), json!(tag_c));
        crate::coordinators::handle_board_request(&db, &coord_key, &[], &cancel_c).unwrap();
        assert!(
            !screen_target::has_window_target_for_session(&coord_sid),
            "cancelling worker ask from coordinator board must clear coordinator window target"
        );

        screen_target::clear_for_session(&coord_sid);
    }

    #[test]
    fn coordinator_worker_window_survives_attention_cycle_and_help_requires_id() {
        // CLI help must ask for the numeric id when an app has several windows open.
        let usage = crate::ghostex_cli::usage::needs_you_usage();
        assert!(
            !usage.contains("frontmost one is used"),
            "CLI help must not claim frontmost window is guessed"
        );
        assert!(
            usage.contains("pass its numeric id"),
            "CLI help must instruct passing the numeric id"
        );

        // Coordinator leaves attention (starts working) then enters attention again while
        // a worker's --window ask is still open.
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"remoteScreenEnabled":true}"#,
        )
        .unwrap();
        let state = crate::server::tests::helpers::test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let owner = Principal::Owner {
            device_id: "owner-mac".into(),
        };

        let (pid3, coord3) = setup_session(
            &db,
            state.metadata.server_id.as_str(),
            temp.path(),
            "Note3C",
        );
        let worker3 = repo
            .create_session(
                json!({ "projectId": pid3, "title": "Note3W" })
                    .as_object()
                    .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        crate::coordinators::insert_coordinator(&db, &pid3, &coord3, "Goal", "").unwrap();
        crate::coordinators::link_thread(&db, &pid3, &worker3, &pid3, &coord3, "Task").unwrap();

        let mut add3 = Map::new();
        add3.insert("projectId".into(), json!(pid3));
        add3.insert("sessionId".into(), json!(worker3));
        add3.insert("op".into(), json!("add"));
        add3.insert("title".into(), json!("Approve Safari 601"));
        let res3 = super::super::handle_needs_you_request_with_window(
            &state,
            &owner,
            &db,
            &repo,
            &add3,
            Some(pinned_window(601, 801, "Safari", "com.apple.Safari")),
        )
        .unwrap();
        let tag3 = res3["tag"].as_str().unwrap().to_string();
        screen_target::record_target_with_tag(
            "notif-coord3-first",
            &coord3,
            Some(tag3),
            pinned_window(601, 801, "Safari", "com.apple.Safari"),
        );

        // Coordinator starts working (leaves attention -> observe_agent_activity_result).
        let coord_session = repo.get_session(&pid3, &coord3).unwrap().unwrap();
        let left_result = json!({
            "previousActivity": "attention",
            "enteredAttention": false,
            "activity": { "activity": "working" },
            "session": coord_session,
        });
        crate::notification_feed::observe_agent_activity_result(
            &state,
            "/api/updateAgentActivity",
            &Map::new(),
            &left_result,
        );
        assert_eq!(
            screen_target::target_for_notification("notif-coord3-first").and_then(|t| t.window_id),
            Some(601),
            "leaving attention must keep still-open worker window notification alive"
        );

        // Even if the in-memory store was emptied (e.g. restart), entering attention again reads
        // open coordinator work asks from SQLite so later notifications still carry window 601.
        screen_target::clear_for_session(&coord3);
        let entered_result = json!({
            "previousActivity": "working",
            "enteredAttention": true,
            "activity": { "activity": "attention", "attentionSource": "needsInput" },
            "session": coord_session,
        });
        crate::notification_feed::observe_agent_activity_result(
            &state,
            "/api/updateAgentActivity",
            &Map::new(),
            &entered_result,
        );
        assert_eq!(
            screen_target::target_for_session(&coord3).and_then(|t| t.window_id),
            Some(601),
            "coordinator later notification must carry open worker window 601 from work asks"
        );
        screen_target::clear_for_session(&coord3);
    }
}
