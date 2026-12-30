//! `/api/restorePreviousSession`: bring a closed session back as a new session that carries the
//! closed one's agent, conversation id, persistence name, pin state, tag, sidebar place (its order,
//! creation time and last activity), title and saved
//! launch (launch settings, account, model and commands), then drop the closed history row. The
//! agent itself comes back when a client attaches: the attach plan is built from those fields, for
//! every agent the same way.
//!
//! CDXC:Sessions 2026-10-14 DECISION:
//! User: "add ONE gxserver restore for closed sessions ... that restores every agent the way the desktop does today (not just Claude/Codex/Pi via /api/openConversation), and make the desktop, the 'ghostex restore-previous-session' CLI and the phone all use it, so there is one restore rule for every client. Move the desktop's restore logic ... into gxserver rather than duplicating it." This is the desktop's former `gpui_restore_previous_session_from_history_id` and its metadata and create-params helpers (apps/desktop/src/app/helpers/remote/previous_sessions.rs), unchanged except that a session with no closed row is refused instead of restored as an empty "Terminal Session", and that the saved launch comes along (`RESTORED_RUNTIME_KEYS`).
//!
//! SEE-ALSO: server/src/server/previous_session_restore_http.rs, server/src/ghostex_cli/previous_sessions.rs, apps/mobile/app/src/sessions/closedSessions.ts.

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};

/// The title a restored session gets when its closed row has none.
const DEFAULT_TITLE: &str = "Terminal Session";

/// CDXC:Sessions 2026-10-16 DECISION:
/// User chose: "restore moves the coordinator record and its threads to the new session, and keeps the closed session's account, model and launch commands." A restore copied only the conversation id, so the session resumed on the default account and model without the flags it ran with (a coordinator lost its role prompt), and a custom agent no longer in the project's agent list resumed nothing at all: its CLI family lives only in the closed row's launch settings, so wake had no command and the pane showed "gxserver did not confirm the zmx provider exists". The closed row's launch settings come along whole, and these runtime keys with them; activity, recovery and switch state stay behind because they describe the old process.
/// SEE-ALSO: server/src/coordinators/restore.rs (the coordinator records), server/src/agent_model_pins.rs (`carry_session_choice`), server/src/domain/repository/session.rs (`create_session`, which carries a box or detected session's whole row itself).
const RESTORED_RUNTIME_KEYS: &[&str] = &[
    "agentCommand",
    "accountBaseCommand",
    "accountCommand",
    "accountId",
    "accountName",
    "accountColor",
    "accountSlot",
    "accountProvider",
    "accountPolicyOverride",
    crate::accounts::space_pool::PICK_KEY,
    crate::flow_lanes::MADE_IN_KEY,
    crate::flow_lanes::KEPT_KEY,
    crate::flow_agent::FLOW_CHAT_KEY,
    "agentModelPin",
    "agentName",
    "agentSessionPath",
    "firstUserMessage",
    "launchAgentId",
    // A session On a hub keeps the hub's id, which its start, resume, fork and mode switches check
    // for a Google login (accounts/hub/mod.rs `session_hub_refusal`); without it the restored
    // session still ran on the hub through `accountBaseCommand`, unchecked.
    crate::accounts::hub::launch::RUNTIME_KEY,
    // CDXC:SessionLinks 2026-10-24 DECISION: User: "when i close a session in the sidebar then i restore it it should keep the links". The restored session is a new row, so its links come along with it: `sessionLinks` (the links that joined by themselves or by hand, the pins, the removed ones, which stay removed, and what was last read about each) and work mode's hand-set `workLinks`. Before this the restored session started with none, and only what its branch or transcript named came back.
    "sessionLinks",
    "workLinks",
    // CDXC:Sessions 2026-12-13 FIX:
    // GitHub #1604: restoring an archived GBot chat, coordinator thread, or automation chat must
    // preserve its GBot ownership (`gbot`), pending NeedsYou items (`sessionNeedsYou`),
    // automation routing (`automationReportsTo`), coordinator origin (`startedByCoordinator`),
    // and worktree association (`worktreeSession`), while intentionally omitting `archivedMeta`.
    "gbot",
    "sessionNeedsYou",
    "automationReportsTo",
    "startedByCoordinator",
    "worktreeSession",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestorePreviousSessionRequest {
    pub project_id: String,
    pub session_id: String,
    /// Stamped on `/api/removeSession` for the closed row.
    pub reason: String,
}

impl RestorePreviousSessionRequest {
    pub fn read(params: &Map<String, Value>) -> Result<Self, DomainStateError> {
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
            return Err(DomainStateError::bad_request(
                "restorePreviousSession needs projectId and sessionId.",
            ));
        };
        Ok(Self {
            project_id,
            session_id,
            reason: text("reason").unwrap_or_else(|| "restorePreviousSession".to_string()),
        })
    }
}

/// Short-lived database access for restore steps so HTTP handlers can release their pooled
/// `state.db` checkout before making internal loopback HTTP calls (`open_conversation_http.rs`,
/// `previous_session_restore_http.rs`).
pub trait RestoreDbAccess {
    fn with_db<R>(
        &self,
        f: impl FnOnce(&DomainRepository<'_>, &Connection) -> Result<R, DomainStateError>,
    ) -> Result<R, DomainStateError>;

    /// Called when everything of the closed session has moved to `restored`, whose row clients got
    /// before that: without its coordinator, crown or work.
    fn carried(&self, _restored: &crate::coordinators::SessionKey) {}
}

struct BorrowedRestoreDb<'a> {
    repository: &'a DomainRepository<'a>,
    db: &'a Connection,
}

impl RestoreDbAccess for BorrowedRestoreDb<'_> {
    fn with_db<R>(
        &self,
        f: impl FnOnce(&DomainRepository<'_>, &Connection) -> Result<R, DomainStateError>,
    ) -> Result<R, DomainStateError> {
        f(self.repository, self.db)
    }
}

/// Restores the session. The closed session's own row is read from `repository` (a legacy
/// history entry has none), and its coordinator records and model choice move to the new session
/// in `db`. `call` performs one of this daemon's own endpoints and answers its `result`. Answers
/// `{ outcome: "restored", projectId, sessionId, zmxName? }` naming the new session.
pub fn restore_previous_session(
    request: &RestorePreviousSessionRequest,
    repository: &DomainRepository<'_>,
    db: &Connection,
    is_user_device: bool,
    call: &dyn Fn(&str, Value) -> Result<Value, DomainStateError>,
) -> Result<Value, DomainStateError> {
    restore_previous_session_with_db(
        request,
        &BorrowedRestoreDb { repository, db },
        is_user_device,
        call,
    )
}

/// Like [`restore_previous_session`], acquiring database access only around local SQLite reads and
/// writes so no pooled checkout is held while waiting on internal loopback `call` requests.
pub fn restore_previous_session_with_db(
    request: &RestorePreviousSessionRequest,
    db_access: &impl RestoreDbAccess,
    is_user_device: bool,
    call: &dyn Fn(&str, Value) -> Result<Value, DomainStateError>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = (request.project_id.as_str(), request.session_id.as_str());
    let stored =
        db_access.with_db(|repository, _| repository.get_session(project_id, session_id))?;
    if !is_user_device {
        if let Some(session) = stored.as_ref() {
            let has_elevated_accept_all = crate::acp::approval::is_accept_all_enabled_value(
                session
                    .pointer("/launchSettings/acceptAllMode")
                    .and_then(Value::as_str),
            );
            let has_elevated_level = crate::acp::approval::stored_session_approval_level(session)
                .is_some_and(|level| level != crate::acp::AcpApprovalLevel::Ask);
            let has_elevated_cmd = [
                "/launchSettings/startupText",
                "/launchSettings/agentCommand",
                "/launchSettings/agentLaunchPlan/startupText",
                "/launchSettings/agentLaunchPlan/command",
                // A restore carries these two over (`RESTORED_RUNTIME_KEYS`), and a wake starts
                // the session with them.
                "/runtimeSettings/agentCommand",
                "/runtimeSettings/accountCommand",
            ]
            .iter()
            .any(|ptr| {
                session
                    .pointer(ptr)
                    .and_then(Value::as_str)
                    .is_some_and(crate::acp::approval::command_has_accept_all_flag)
            });
            if has_elevated_accept_all || has_elevated_level || has_elevated_cmd {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Only your own devices can restore a session that ran with accept-all or elevated approval."
                        .to_string(),
                });
            }
        }
    }
    let previous = call(
        "/api/listPreviousSessions",
        json!({
            "includeActive": false,
            "includePrevious": true,
            "exactSession": true,
            "limit": 20,
            "projectId": project_id,
            "query": session_id,
        }),
    )?;
    let Some(row) = closed_row(&previous, project_id, session_id) else {
        return Err(DomainStateError::not_found(
            "This closed chat is gone, so it can't be restored.",
        ));
    };
    let mut create_body = create_params(project_id, session_id, row, stored.as_ref());
    if let (Some(title), Some(created_at)) = (
        create_body["title"].as_str(),
        create_body["createdAt"].as_str(),
    ) {
        let old = (project_id.to_string(), session_id.to_string());
        let dated = db_access.with_db(|_, db| {
            Ok(crate::chief::restored_chat_title(
                db, &old, title, created_at,
            ))
        })?;
        if let Some(dated) = dated {
            create_body["title"] = json!(dated);
        }
    }
    if !is_user_device {
        if let Some(obj) = create_body.as_object_mut() {
            if let Some(launch) = obj.get_mut("launchSettings").and_then(Value::as_object_mut) {
                launch.remove("agentLaunchPlan");
                launch.remove("startupText");
                if crate::acp::approval::is_accept_all_enabled_value(
                    launch.get("acceptAllMode").and_then(Value::as_str),
                ) {
                    launch.remove("acceptAllMode");
                }
            }
            if let Some(rt) = obj
                .get_mut("runtimeSettings")
                .and_then(Value::as_object_mut)
            {
                rt.remove(crate::acp::SESSION_ACP_APPROVAL_LEVEL_KEY);
            }
        }
    }
    let created = call("/api/createSession", create_body)?;
    let session = created.get("session");
    let Some(restored_id) = non_empty(session, "sessionId") else {
        return Err(DomainStateError::bad_request(
            "The closed session could not be restored.",
        ));
    };
    let restored_project = non_empty(session, "projectId").unwrap_or(project_id.to_string());
    let carry_result = db_access.with_db(|repository, db| {
        let old = (project_id.to_string(), session_id.to_string());
        // Ghostex AI's own work stays where its next chat takes it over.
        let keeps_work = crate::chief::is_recorded_chat(db, &old);
        if !keeps_work {
            crate::coordinators::carry_coordinator_to_restored_session(
                db,
                &old,
                &(restored_project.clone(), restored_id.clone()),
            )?;
        } else {
            // What its threads sent to the Inbox stands in its own transcript, as its secret lines do.
            crate::inbox_deliveries::carry_to_restored_session(
                db,
                &old,
                &(restored_project.clone(), restored_id.clone()),
            )
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
            // The chat's own secret lines come along all the same.
            crate::secret_requests::carry_lines_to_restored_session(
                db,
                &old,
                &(restored_project.clone(), restored_id.clone()),
            )
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        }
        crate::agent_model_pins::carry_session_choice(
            (project_id, session_id),
            (&restored_project, &restored_id),
        );
        // Its own work items and Topic, and what `agents send --with-next` held for it, come along.
        if !keeps_work {
            crate::coordinators::carry_session_work(
                db,
                &old,
                &(restored_project.clone(), restored_id.clone()),
            );
        }
        crate::visual_pages::moved::carry_to_restored_chat(
            db,
            (project_id, session_id),
            (&restored_project, &restored_id),
        );
        crate::session_chat_send::move_held_with_next(
            db,
            (project_id, session_id),
            (&restored_project, &restored_id),
        );
        crate::agents::standing_role::carry_standing_role(
            db,
            (project_id, session_id),
            (&restored_project, &restored_id),
        );
        crate::chief::carry_restored_chat(
            db,
            &old,
            &(restored_project.clone(), restored_id.clone()),
        )?;
        crate::session_chat_draft_versions::carry_unsent(
            db,
            (project_id, session_id),
            (&restored_project, &restored_id),
        )?;
        if !keeps_work {
            crate::coordinators::carry_role_addresses_on_restore(
                db,
                repository.server_id.as_str(),
                &old,
                &(restored_project.clone(), restored_id.clone()),
            );
        }
        // Last: the replacement is removed again when a step before this one fails.
        crate::session_chat_queue_stranded::move_queue_to_restored(
            db,
            (project_id, session_id),
            (&restored_project, &restored_id),
        )?;
        Ok(keeps_work)
    });
    if let Err(error) = &carry_result {
        // Compensate for `/api/createSession` so a post-create DB checkout or carry failure does
        // not leave an untracked replacement session behind; if cleanup itself fails, preserve the
        // created session identity in the error so recovery remains possible.
        if call(
            "/api/removeSession",
            json!({
                "projectId": restored_project,
                "reason": "restoreCarryFailed",
                "sessionId": restored_id,
            }),
        )
        .is_err()
        {
            return Err(DomainStateError {
                code: error.code,
                message: format!(
                    "{} (replacement session {restored_project}/{restored_id} was created and could not be removed automatically)",
                    error.message
                ),
            });
        }
        if error.code == "internalError" {
            eprintln!("Could not carry a closed chat's work: {}", error.message);
            return Err(DomainStateError {
                code: error.code,
                message: "Couldn't bring this chat's work along, so it wasn't restored. Try again, or restart Ghostex if it keeps happening.".to_string(),
            });
        }
        return Err(error.clone());
    }
    let keeps_work = carry_result.unwrap_or(false);
    db_access.carried(&(restored_project.clone(), restored_id.clone()));
    // A failure here leaves an extra history row and changes nothing else.
    let _ = call(
        "/api/removeSession",
        json!({
            "projectId": project_id,
            "reason": request.reason,
            "sessionId": session_id,
        }),
    );
    let mut answer =
        json!({ "outcome": "restored", "projectId": restored_project, "sessionId": restored_id });
    if let Some(zmx_name) = non_empty(session, "zmxName") {
        answer["zmxName"] = Value::String(zmx_name);
    }
    let (restored_threads, threads_not_restored) = restore_threads_closed_with_coordinator(
        &if keeps_work {
            (project_id.to_string(), session_id.to_string())
        } else {
            (restored_project, restored_id)
        },
        db_access,
        is_user_device,
        call,
    );
    if !restored_threads.is_empty() {
        answer["restoredThreads"] = json!(restored_threads);
    }
    if threads_not_restored > 0 {
        answer["threadsNotRestored"] = json!(threads_not_restored);
    }
    Ok(answer)
}

/// Restores the threads that closing this coordinator closed with it (see the CDXC:Coordinators
/// 2026-11-02 DECISION on `close_threads_with_coordinator` in
/// server/src/server/coordinator_close.rs). Each comes back through this same restore, which moves
/// its thread link onto its new session, so it sits under the coordinator again on its own
/// conversation. A thread that was brought back by hand meanwhile is left as it is. Answers the new
/// sessions' ids and how many could not come back.
fn restore_threads_closed_with_coordinator(
    coordinator: &crate::coordinators::SessionKey,
    db_access: &impl RestoreDbAccess,
    is_user_device: bool,
    call: &dyn Fn(&str, Value) -> Result<Value, DomainStateError>,
) -> (Vec<String>, usize) {
    let Ok(threads) = db_access.with_db(|_, db| {
        crate::coordinators::threads_closed_with_coordinator(db, coordinator)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))
    }) else {
        return (Vec::new(), 0);
    };
    let mut restored = Vec::new();
    let mut not_restored = 0;
    let mut retain_markers: Vec<crate::coordinators::SessionKey> = Vec::new();
    for thread in threads {
        let still_closed = match db_access
            .with_db(|repository, _| repository.get_session(&thread.project_id, &thread.session_id))
        {
            Ok(session) => session.is_some_and(|session| {
                crate::presentation::effective_lifecycle_state(&session) == "stopped"
            }),
            Err(_) => {
                // Distinguish a DB checkout/read failure from a confirmed open thread: report it
                // in `threadsNotRestored` and retain its `closedWithCoordinatorAt` marker.
                not_restored += 1;
                retain_markers.push((thread.project_id, thread.session_id));
                continue;
            }
        };
        if !still_closed {
            continue;
        }
        let request = RestorePreviousSessionRequest {
            project_id: thread.project_id,
            session_id: thread.session_id,
            reason: "coordinatorRestored".to_string(),
        };
        match restore_previous_session_with_db(&request, db_access, is_user_device, call) {
            Ok(answer) => restored.extend(non_empty(Some(&answer), "sessionId")),
            Err(error) => {
                not_restored += 1;
                if error.code == "internalError" {
                    retain_markers.push((request.project_id, request.session_id));
                }
            }
        }
    }
    let _ = db_access.with_db(|_, db| {
        let _ = crate::coordinators::clear_threads_closed_with_coordinator_except(
            db,
            coordinator,
            &retain_markers,
        );
        Ok(())
    });
    (restored, not_restored)
}

/// The closed row for the session; a row still marked running is taken only when no stopped one
/// matches.
fn closed_row<'a>(
    previous: &'a Value,
    project_id: &str,
    session_id: &str,
) -> Option<&'a Map<String, Value>> {
    let mut running_match = None;
    for row in previous
        .get("results")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_object)
    {
        if text(row, "projectId") != Some(project_id) || text(row, "sessionId") != Some(session_id)
        {
            continue;
        }
        let running = row.get("isRunning").and_then(Value::as_bool) == Some(true)
            || row.get("lifecycleState").and_then(Value::as_str) == Some("running")
            || row.get("providerSessionState").and_then(Value::as_str) == Some("running");
        if !running {
            return Some(row);
        }
        running_match.get_or_insert(row);
    }
    running_match
}

fn create_params(
    project_id: &str,
    session_id: &str,
    row: &Map<String, Value>,
    stored: Option<&Value>,
) -> Value {
    let title = ["displayTitle", "primaryTitle", "title"]
        .iter()
        .find_map(|key| text(row, key))
        .unwrap_or(DEFAULT_TITLE);
    let mut create = Map::new();
    create.insert("kind".into(), json!("terminal"));
    if let Some(agent_id) = text(row, "agentId") {
        create.insert("agentId".into(), json!(agent_id));
    }
    create.insert("lifecycleState".into(), json!("running"));
    create.insert("projectId".into(), json!(project_id));
    create.insert("restoredFromSessionId".into(), json!(session_id));
    create.insert("surface".into(), json!("workspace"));
    create.insert("title".into(), json!(title));
    if let Some(launch_settings) = stored
        .and_then(|session| session.get("launchSettings"))
        .and_then(Value::as_object)
        .filter(|settings| !settings.is_empty())
    {
        create.insert("launchSettings".into(), json!(launch_settings));
    }
    let mut runtime_settings: Map<String, Value> = stored
        .and_then(|session| session.get("runtimeSettings"))
        .and_then(Value::as_object)
        .map(|stored_runtime| {
            RESTORED_RUNTIME_KEYS
                .iter()
                .filter_map(|key| {
                    let value = stored_runtime.get(*key)?;
                    (!value.is_null()).then(|| ((*key).to_string(), value.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    for key in [
        "agentSessionId",
        "sessionPersistenceName",
        "sessionPersistenceProvider",
    ] {
        if let Some(value) = text(row, key) {
            runtime_settings.insert(key.to_string(), json!(value));
        }
    }
    // Same place in the list (CDXC:Sessions 2026-12-03 in domain/normalize/session.rs): the
    // closed row's creation time, and its last meaningful activity as the new row's last active
    // time, which the Last activity order reads once the activity it came from stays behind.
    // Bringing it back is the user taking it out again, so the tidy pass treats it as one it parked
    // for that quiet stretch (server/session_auto_park.rs `autoPark.activityAt`) and leaves it
    // until it is used again; otherwise an old chat reopened would be parked on the next sweep.
    if let Some(stored) = stored {
        if let Some(created) = stored.get("createdAt").and_then(Value::as_str) {
            create.insert("createdAt".into(), json!(created));
        }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let active = crate::presentation::session_meaningful_activity_at(stored, &now);
        if !active.is_empty() {
            create.insert("lastActiveAt".into(), json!(active));
            runtime_settings.insert("autoPark".into(), json!({ "activityAt": active }));
        }
    }
    if !runtime_settings.is_empty() {
        create.insert("runtimeSettings".into(), Value::Object(runtime_settings));
    }
    // CDXC:Sessions 2026-12-30 DECISION:
    // User: "i had this in pinned, i close it by mistake, hit undo, and it went back in sessions not in pinned". A closed row keeps its `isPinned` and `sidebarOrder` in SQLite, so restoring it carries `isPinned` along with `sidebarOrder` and puts it back in Pinned at the same slot.
    let is_pinned = stored
        .and_then(|session| session.get("isPinned"))
        .or_else(|| row.get("isPinned"))
        .and_then(Value::as_bool)
        == Some(true);
    if is_pinned {
        create.insert("isPinned".into(), json!(true));
    }
    if let Some(tag) = text(row, "sessionTag") {
        create.insert("sessionTag".into(), json!(tag));
    }
    if let Some(order) = row
        .get("sidebarOrder")
        .or_else(|| stored.and_then(|session| session.get("sidebarOrder")))
        .filter(|order| order.is_number())
    {
        create.insert("sidebarOrder".into(), order.clone());
    }
    Value::Object(create)
}

fn text<'a>(row: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn non_empty(value: Option<&Value>, key: &str) -> Option<String> {
    value?
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::get_gxserver_paths;
    use crate::storage::{initialize_gxserver_storage, open_gxserver_database};

    fn params(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("params object")
    }

    #[test]
    fn a_closed_session_comes_back_with_its_links() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let repository = DomainRepository::new(&db, "S1");
        let project = repository
            .create_project(&params(
                json!({ "name": "Links", "path": std::env::temp_dir() }),
            ))
            .expect("create project");
        let project_id = project["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let links = json!({
            "items": [
                { "key": "pr:maddada/ghostex#286", "source": "user" },
                { "key": "issue:maddada/ghostex#283", "source": "closes", "via": "#284" },
                { "key": "linear:GHX-7", "source": "mentioned" },
            ],
            "removed": ["pr:maddada/ghostex#279"],
            "removedItems": [{ "key": "pr:maddada/ghostex#279", "source": "agentOpened" }],
            "pinned": ["issue:maddada/ghostex#283"],
            "read": { "pr:maddada/ghostex#286": { "state": "merged", "title": "feat", "readAt": 1 } },
        });
        let work_links = json!({ "pullRequest": "286" });
        let session = repository
            .create_session(
                &params(json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "agentId": "codex",
                    "title": "Linked session",
                    "lifecycleState": "running",
                    "runtimeSettings": { "sessionLinks": links, "workLinks": work_links },
                })),
                false,
            )
            .expect("create session");
        let session_id = session["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();

        // Closed the way the sidebar's Close leaves it: the row stays, stopped.
        repository
            .update_session_for_lifecycle(&params(json!({
                "projectId": project_id,
                "sessionId": session_id,
                "lifecycleState": "stopped",
            })))
            .expect("close session");

        let call = |path: &str, body: Value| -> Result<Value, DomainStateError> {
            match path {
                "/api/listPreviousSessions" => Ok(json!({ "results": [{
                    "projectId": project_id,
                    "sessionId": session_id,
                    "title": "Linked session",
                    "agentId": "codex",
                    "lifecycleState": "stopped",
                }] })),
                "/api/createSession" => Ok(json!({
                    "session": repository.create_session(&params(body), false)?,
                })),
                "/api/removeSession" => Ok(json!({})),
                other => panic!("unexpected call {other}"),
            }
        };
        let request = RestorePreviousSessionRequest {
            project_id: project_id.clone(),
            session_id: session_id.clone(),
            reason: "test".to_string(),
        };
        let answer =
            restore_previous_session(&request, &repository, &db, true, &call).expect("restore");
        let restored_id = answer["sessionId"].as_str().expect("restored id");
        assert_ne!(restored_id, session_id);
        let restored = repository
            .get_session(&project_id, restored_id)
            .expect("read restored")
            .expect("restored row");

        assert_eq!(
            restored.pointer("/runtimeSettings/sessionLinks"),
            Some(&links)
        );
        assert_eq!(
            restored.pointer("/runtimeSettings/workLinks"),
            Some(&work_links)
        );
        let stored = crate::session_links::stored_session_links(&restored);
        assert_eq!(stored.items.len(), 3);
        assert!(stored.is_pinned("issue:maddada/ghostex#283"));
        // A link the person removed stays removed.
        assert!(stored.is_removed("pr:maddada/ghostex#279"));
        assert!(stored.read.contains_key("pr:maddada/ghostex#286"));
    }

    #[test]
    fn restoring_a_coordinator_brings_back_the_threads_its_close_took() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let repository = DomainRepository::new(&db, "S1");
        let project = repository
            .create_project(&params(
                json!({ "name": "Coordinated", "path": std::env::temp_dir() }),
            ))
            .expect("create project");
        let project_id = project["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let create = |title: &str, lifecycle: &str| -> String {
            repository
                .create_session(
                    &params(json!({
                        "projectId": project_id,
                        "kind": "agent",
                        "agentId": "claude",
                        "title": title,
                        "lifecycleState": lifecycle,
                    })),
                    false,
                )
                .expect("create session")["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string()
        };
        let close = |session_id: &str| {
            repository
                .update_session_for_lifecycle(&params(json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "lifecycleState": "stopped",
                })))
                .expect("close session");
        };
        let coordinator = create("Main Coordinator", "running");
        let working = create("Working thread", "running");
        let asleep = create("Sleeping thread", "sleeping");
        let done = create("Done thread", "running");
        crate::coordinators::insert_coordinator(&db, &project_id, &coordinator, "", "")
            .expect("coordinator");
        for thread in [&working, &asleep, &done] {
            crate::coordinators::link_thread(
                &db,
                &project_id,
                thread,
                &project_id,
                &coordinator,
                "task",
            )
            .expect("link thread");
        }
        crate::coordinators::set_thread_resolved(&db, &project_id, &done, true).expect("resolve");
        let coordinator_key = (project_id.clone(), coordinator.clone());

        // Closing the coordinator takes its three open threads, the done one included.
        let open = crate::coordinators::threads_open_under(&db, &repository, &coordinator_key)
            .expect("open threads");
        let mut open_ids: Vec<String> = open
            .iter()
            .map(|thread| thread.session_id.clone())
            .collect();
        open_ids.sort();
        let mut expected = vec![working.clone(), asleep.clone(), done.clone()];
        expected.sort();
        assert_eq!(open_ids, expected);
        close(&coordinator);
        for thread in &open {
            close(&thread.session_id);
            crate::coordinators::mark_thread_closed_with_coordinator(&db, &thread.key())
                .expect("mark");
        }

        let call = |path: &str, body: Value| -> Result<Value, DomainStateError> {
            match path {
                "/api/listPreviousSessions" => {
                    let wanted = body["query"].as_str().unwrap_or_default().to_string();
                    let row = repository
                        .get_session(&project_id, &wanted)?
                        .expect("closed row");
                    Ok(json!({ "results": [{
                        "projectId": project_id,
                        "sessionId": wanted,
                        "title": row["title"],
                        "agentId": "claude",
                        "lifecycleState": "stopped",
                    }] }))
                }
                "/api/createSession" => Ok(json!({
                    "session": repository.create_session(&params(body), false)?,
                })),
                "/api/removeSession" => Ok(json!({})),
                other => panic!("unexpected call {other}"),
            }
        };
        let request = RestorePreviousSessionRequest {
            project_id: project_id.clone(),
            session_id: coordinator.clone(),
            reason: "test".to_string(),
        };
        let answer =
            restore_previous_session(&request, &repository, &db, true, &call).expect("restore");
        let restored = (
            project_id.clone(),
            answer["sessionId"]
                .as_str()
                .expect("restored id")
                .to_string(),
        );
        let restored_threads = answer["restoredThreads"]
            .as_array()
            .expect("restored threads");
        assert_eq!(restored_threads.len(), 2);

        // The two that were not done come back under the restored coordinator, unmarked and not
        // done; the done one stays done and closed.
        let threads =
            crate::coordinators::list_threads_for(&db, &restored.0, &restored.1).expect("threads");
        let open_now: Vec<_> = threads
            .iter()
            .filter(|thread| !thread.is_resolved())
            .collect();
        assert_eq!(open_now.len(), 2);
        for thread in open_now {
            assert!(thread.closed_with_coordinator_at.is_none());
            assert!(restored_threads
                .iter()
                .any(|id| id.as_str() == Some(thread.session_id.as_str())));
        }
        assert!(threads
            .iter()
            .any(|thread| thread.session_id == done && thread.is_resolved()));
    }

    #[test]
    fn restoring_a_closed_pinned_session_keeps_it_pinned_in_order() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let repository = DomainRepository::new(&db, "S1");
        let project = repository
            .create_project(&params(
                json!({ "name": "Pinned", "path": std::env::temp_dir() }),
            ))
            .expect("create project");
        let project_id = project["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();

        let create = |title: &str| -> String {
            repository
                .create_session(
                    &params(json!({
                        "projectId": project_id,
                        "kind": "agent",
                        "agentId": "claude",
                        "title": title,
                        "lifecycleState": "running",
                    })),
                    false,
                )
                .expect("create session")["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string()
        };
        let pinned_first = create("Pinned first");
        let pinned_middle = create("Pinned middle");
        let pinned_last = create("Pinned last");
        let regular = create("Regular session");

        for (session_id, order) in [
            (&pinned_first, 1000),
            (&pinned_middle, 2000),
            (&pinned_last, 3000),
        ] {
            repository
                .update_session(&params(json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "isPinned": true,
                    "sidebarOrder": order,
                })))
                .expect("pin session");
        }

        // Close the middle pinned session and the regular session the way sidebar Close does.
        for session_id in [&pinned_middle, &regular] {
            repository
                .update_session_for_lifecycle(&params(json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "lifecycleState": "stopped",
                })))
                .expect("close session");
        }

        let call = |path: &str, body: Value| -> Result<Value, DomainStateError> {
            match path {
                "/api/listPreviousSessions" => {
                    let wanted = body["query"].as_str().unwrap_or_default().to_string();
                    let row = repository
                        .get_session(&project_id, &wanted)?
                        .expect("closed row");
                    Ok(json!({ "results": [{
                        "projectId": project_id,
                        "sessionId": wanted,
                        "title": row["title"],
                        "agentId": "claude",
                        "lifecycleState": "stopped",
                        "isPinned": row["isPinned"],
                        "sidebarOrder": row["sidebarOrder"],
                    }] }))
                }
                "/api/createSession" => Ok(json!({
                    "session": repository.create_session(&params(body), false)?,
                })),
                "/api/removeSession" => Ok(json!({})),
                other => panic!("unexpected call {other}"),
            }
        };

        let restored_pinned_answer = restore_previous_session(
            &RestorePreviousSessionRequest {
                project_id: project_id.clone(),
                session_id: pinned_middle.clone(),
                reason: "restorePreviousSession".to_string(),
            },
            &repository,
            &db,
            true,
            &call,
        )
        .expect("restore pinned");
        let restored_pinned_id = restored_pinned_answer["sessionId"]
            .as_str()
            .expect("restored pinned id");
        let restored_pinned = repository
            .get_session(&project_id, restored_pinned_id)
            .expect("read restored pinned")
            .expect("restored pinned row");
        assert_eq!(restored_pinned["isPinned"], json!(true));
        assert_eq!(restored_pinned["sidebarOrder"].as_f64(), Some(2000.0));

        // A non-pinned session still restores as non-pinned.
        let restored_regular_answer = restore_previous_session(
            &RestorePreviousSessionRequest {
                project_id: project_id.clone(),
                session_id: regular.clone(),
                reason: "restorePreviousSession".to_string(),
            },
            &repository,
            &db,
            true,
            &call,
        )
        .expect("restore regular");
        let restored_regular_id = restored_regular_answer["sessionId"]
            .as_str()
            .expect("restored regular id");
        let restored_regular = repository
            .get_session(&project_id, restored_regular_id)
            .expect("read restored regular")
            .expect("restored regular row");
        assert_eq!(restored_regular["isPinned"], json!(false));
    }

    #[test]
    fn restoring_ghostex_ais_last_chat_leaves_its_work_to_its_next_one() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let repository = DomainRepository::new(&db, "S1");
        let project = repository
            .create_project(&params(
                json!({ "name": "Home", "path": std::env::temp_dir() }),
            ))
            .expect("create project");
        let project_id = project["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let create = |title: &str, lifecycle: &str| -> String {
            repository
                .create_session(
                    &params(json!({
                        "projectId": project_id,
                        "kind": "agent",
                        "agentId": "claude",
                        "title": title,
                        "lifecycleState": lifecycle,
                    })),
                    false,
                )
                .expect("create session")["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string()
        };
        // Closed: the current chat, and one from before the record kept closed chats.
        let last = create("Ghostex AI", "stopped");
        let older = create("Ghostex AI \u{b7} 8 Nov, 13:30", "stopped");
        let other = create("Ghostex AI \u{b7} plans", "stopped");
        let thread = create("Working thread", "running");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('chiefSession', ?1, '')",
            [json!({
                "projectId": project_id,
                "sessionId": last,
                "agentId": "claude",
                "createdAt": "2026-12-29T00:00:00Z",
            })
            .to_string()],
        )
        .expect("record");
        crate::coordinators::insert_coordinator(&db, &project_id, &last, "The goal", "")
            .expect("coordinator");
        crate::coordinators::link_thread(&db, &project_id, &thread, &project_id, &last, "task")
            .expect("link thread");

        let call = |path: &str, body: Value| -> Result<Value, DomainStateError> {
            match path {
                "/api/listPreviousSessions" => {
                    let wanted = body["query"].as_str().unwrap_or_default().to_string();
                    let row = repository
                        .get_session(&project_id, &wanted)?
                        .expect("closed row");
                    Ok(json!({ "results": [{
                        "projectId": project_id,
                        "sessionId": wanted,
                        "title": row["title"],
                        "agentId": "claude",
                        "lifecycleState": "stopped",
                    }] }))
                }
                "/api/createSession" => Ok(json!({
                    "session": repository.create_session(&params(body), false)?,
                })),
                "/api/removeSession" => Ok(json!({})),
                other => panic!("unexpected call {other}"),
            }
        };
        let restore = |session_id: &str| -> String {
            let request = RestorePreviousSessionRequest {
                project_id: project_id.clone(),
                session_id: session_id.to_string(),
                reason: "test".to_string(),
            };
            restore_previous_session(&request, &repository, &db, true, &call).expect("restore")
                ["sessionId"]
                .as_str()
                .expect("restored id")
                .to_string()
        };
        let restored = [restore(&last), restore(&older)];
        restore(&other);

        let record = crate::chief::read_record(&db).expect("record");
        assert_eq!(record.session_id, last);
        let mut earlier: Vec<&str> = record
            .earlier
            .iter()
            .map(|chat| chat.session_id.as_str())
            .collect();
        earlier.sort_unstable();
        let mut expected: Vec<&str> = restored.iter().map(String::as_str).collect();
        expected.sort_unstable();
        assert_eq!(earlier, expected);

        let kept = crate::coordinators::read_coordinator(&db, &project_id, &last)
            .expect("read")
            .expect("coordinator stays with the recorded chat");
        assert_eq!(kept.goal, "The goal");
        let threads =
            crate::coordinators::list_threads_for(&db, &project_id, &last).expect("threads");
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].session_id, thread);
    }
}
