//! Host-local handoff phases and peer reconciliation.
use super::super::{create, records, remote_threads, role_addresses, state, work};
use super::*;

fn parse_carry_notes(params: &Map<String, Value>) -> Vec<usize> {
    params
        .get("carryNotes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_u64)
                .filter(|v| *v > 0)
                .map(|v| v as usize)
                .collect()
        })
        .unwrap_or_default()
}

const SERVER_PREPARED_HANDOFF_KEYS: &[&str] = &[
    "op",
    "handoffId",
    "freshSuccessor",
    "carryV2State",
    "modelFallback",
    "approvalNotRaised",
    "itemNumberMap",
];

fn handoff_import_options(
    db: &Connection,
    source_key: &SessionKey,
    params: &Map<String, Value>,
    manager: bool,
    dry_run: bool,
    handoff_id: Option<String>,
) -> ImportOptions {
    let fresh_successor = params
        .get("freshSuccessor")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let carry_v2 = is_coordinator_v2(db, source_key)
        && params
            .get("carryV2State")
            .and_then(Value::as_bool)
            .unwrap_or(fresh_successor || manager);
    let model_fallback = params
        .get("modelFallback")
        .and_then(|v| {
            serde_json::from_value::<super::super::v2_rollout::ModelFallbackInfo>(v.clone()).ok()
        })
        .filter(|info| !info.is_empty());
    let approval_not_raised = params
        .get("approvalNotRaised")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    ImportOptions {
        dry_run,
        include_sleeping: params.get("skipSleeping") != Some(&Value::Bool(true))
            && params
                .get("includeSleeping")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        skip_sleeping: params
            .get("skipSleeping")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        no_page: params
            .get("noPage")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        no_note: true,
        include_parked: params
            .get("includeParked")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        carry_notes: parse_carry_notes(params),
        carry_notes_ref: params
            .get("carryNotesRef")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        handoff_id,
        transfer_pending: true,
        carry_v2_state: carry_v2,
        preserve_work_numbers: carry_v2,
        automations_move_on_commit: carry_v2,
        model_fallback,
        approval_not_raised,
        allow_v1_dest_on_cancel: false,
        skip_later_conversions: false,
        cancel_restore: false,
        fill_only_empty_v2_state: !fresh_successor,
        cancel_item_number_map: std::collections::HashMap::new(),
        merge_into_main: false,
    }
}

fn authorize_handoff_caller(
    db: &Connection,
    caller: &Principal,
    source_key: &SessionKey,
    target_key: Option<&SessionKey>,
) -> Result<(), DomainStateError> {
    if caller.is_users_own_caller() || matches!(caller, Principal::Peer { .. }) {
        return Ok(());
    }
    match caller {
        Principal::Session {
            role: SessionRole::Head,
            ..
        } => Ok(()),
        Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            if records::read_thread(db, project_id, session_id)?.is_some() {
                return Err(forbidden(
                    "Worker threads cannot manage coordinator handoffs.",
                ));
            }
            let caller_key = (project_id.clone(), session_id.clone());
            if &caller_key == source_key || target_key.is_some_and(|t| t == &caller_key) {
                Ok(())
            } else {
                Err(forbidden(
                    "A coordinator can only manage handoffs involving itself.",
                ))
            }
        }
        _ => Err(forbidden(
            "Only you, Ghostex AI, or the involved coordinator can manage this handoff.",
        )),
    }
}

struct PreparedSuccessor {
    key: SessionKey,
    global_ref: String,
    title: String,
    model_fallback: Option<super::super::v2_rollout::ModelFallbackInfo>,
    approval_not_raised: Option<String>,
}

/// Prepares a blank Coordinator v2 successor directly at its final version (v2), avoiding the
/// double-address churn of creating a v1 coordinator and then upgrading it to v2.
fn create_final_v2_successor(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    source_key: &SessionKey,
    requested_title: Option<&str>,
) -> Result<PreparedSuccessor, DomainStateError> {
    let source_session = repository
        .get_session(&source_key.0, &source_key.1)?
        .ok_or_else(|| DomainStateError::not_found("Source coordinator session does not exist."))?;
    let project = repository.get_project(&source_key.0)?.ok_or_else(|| {
        DomainStateError::not_found("Source coordinator's project does not exist.")
    })?;
    let raw_title = requested_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            source_session
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Coordinator")
                .trim_end_matches(" (v1 backup)")
                .to_string()
        });

    let mut req = Map::new();
    req.insert("projectId".into(), json!(source_key.0));
    req.insert("title".into(), json!(raw_title));
    super::super::v2_rollout::populate_successor_session_create_params(
        &mut req,
        &project,
        &source_session,
        source_key,
    );
    req.insert(
        "coordinator".into(),
        json!({ "goal": "", "instructions": "", "firstRequest": "" }),
    );
    let mut prepared_req = crate::server::prepare_coordinator_create_params(&req)?;
    crate::no_project::place_home_cwd(&project, &mut prepared_req);
    let successor = super::super::v2_rollout::create_successor_session_params(
        db,
        &project,
        &source_session,
        &prepared_req,
    )?;
    let created_session = repository.create_session(&successor.create_params, false)?;
    let new_project_id = created_session
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or(&source_key.0)
        .to_string();
    let new_session_id = created_session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if new_session_id.is_empty() {
        return Err(DomainStateError {
            code: "internalError",
            message: "Created successor session is missing sessionId.".to_string(),
        });
    }
    let new_key = (new_project_id.clone(), new_session_id.clone());
    let mut upd = Map::new();
    upd.insert("projectId".into(), json!(new_project_id));
    upd.insert("sessionId".into(), json!(new_session_id));
    upd.insert("title".into(), json!(raw_title));
    repository.update_session(&upd)?;

    create::register_created_coordinator(db, &prepared_req, &created_session)?;
    // Stamp final v2 version immediately BEFORE announcing or assigning any address.
    stamp_coordinator(db, &new_key, CoordinatorVersion::V2)?;
    let mut store = read_rollout_store(db);
    store.releases.insert(
        format!("{}:{}", new_key.0, new_key.1),
        latest_release(CoordinatorVersion::V2).to_string(),
    );
    write_rollout_store(db, &store)?;

    let new_ref =
        create_global_session_ref(state.metadata.server_id.as_str(), &new_key.0, &new_key.1);
    Ok(PreparedSuccessor {
        key: new_key,
        global_ref: new_ref,
        title: raw_title,
        model_fallback: successor.model_fallback,
        approval_not_raised: successor.approval_not_raised,
    })
}

pub(crate) async fn handle_role_handoff_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |error: DomainStateError| {
        domain_error_response(endpoint_path.clone(), request_id.clone(), error)
    };
    let params = match read_domain_rpc_params(body) {
        Ok(p) => p,
        Err(err) => return fail(err),
    };
    let op = params
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("status")
        .trim()
        .to_string();

    for field in ["fromServerId", "toServerId"] {
        if params
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|id| id != state.metadata.server_id.as_str())
        {
            return fail(forbidden(
                "Choose the source and successor on this coordinator host.",
            ));
        }
    }
    // Only the authenticated successor can acknowledge. An owner override is
    // separate from that receipt and must never skip transfer.
    let own = caller.is_users_own_caller();
    let manager = own
        || matches!(
            caller,
            Principal::Session {
                role: SessionRole::Head,
                ..
            } | Principal::Peer { .. }
        );
    if !manager
        && !matches!(
            caller,
            Principal::Session {
                role: SessionRole::Coordinator,
                ..
            }
        )
    {
        return fail(forbidden(
            "Only the owner, Ghostex AI or the involved coordinator may review a handoff.",
        ));
    }
    if !own
        && !matches!(caller, Principal::Peer { .. })
        && (params.get("carryNotesRef") == Some(&Value::Bool(true))
            || params
                .get("carryNotes")
                .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty())))
    {
        return fail(forbidden("Select notes on the owner's device."));
    }
    let run_state = state.clone();
    let caller_owned = caller.clone();
    let op_clone = op.clone();
    let params_clone = params.clone();

    enum PostStep {
        None,
        SyncRemoteAndSave {
            handoff_id: String,
            moved_remote_threads: Vec<MovedRemoteThread>,
        },
        CancelFollowup {
            moved_remote_threads: Vec<MovedRemoteThread>,
            successor_note: Option<OldCoordinatorNote>,
        },
        DeliverOldNote(OldCoordinatorNote),
    }

    let run = move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        let server_id = run_state.metadata.server_id.as_str();
        let text = |k: &str| {
            params_clone
                .get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };

        // Every handoff write that publishes presentation deltas runs through `presentation_write`
        // so `presentation_event_sequence` is always taken before SQLite's `BEGIN IMMEDIATE` write
        // lock and events are broadcast only after commit succeeds (never on rollback).
        match op_clone.as_str() {
            "list" => {
                let filter = match (text("projectId"), text("sessionId")) {
                    (Some(p), Some(s)) => Some((p, s)),
                    _ => None,
                };
                if !manager {
                    let key=filter.as_ref().ok_or_else(||forbidden("List handoffs for your own chat."))?;
                    authorize_handoff_caller(&db,&caller_owned,key,None)?;
                }
                let limit = params_clone
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(20)
                    .clamp(1, 100) as usize;
                let items: Vec<Value> = list_handoffs(&db, filter.as_ref(), limit)?
                    .into_iter()
                    .map(|h| h.to_json())
                    .collect();
                Ok::<_, DomainStateError>((json!({ "handoffs": items }), PostStep::None))
            }
            "status" => {
                if let Some(hid) = text("handoffId") {
                    let rec = read_handoff(&db, &hid)?.ok_or_else(|| {
                        DomainStateError::not_found(format!("No handoff {hid}."))
                    })?;
                    let src_key = (rec.source_project_id.clone(), rec.source_session_id.clone());
                    let dest=rec.target_project_id.clone().zip(rec.target_session_id.clone());
                    authorize_handoff_caller(&db,&caller_owned,&src_key,dest.as_ref())?;
                    let compaction = compaction_handoff_status(&db, &repository, &src_key);
                    let mut out = rec.to_json();
                    out["compactionPolicy"] = compaction;
                    return Ok((out, PostStep::None));
                }
                let (Some(pid), Some(sid)) = (
                    text("fromProjectId").or_else(|| text("projectId")),
                    text("fromSessionId").or_else(|| text("sessionId")),
                ) else {
                    return Err(DomainStateError::bad_request(
                        "Pass handoffId or projectId + sessionId.",
                    ));
                };
                let key = (pid, sid);
                authorize_handoff_caller(&db,&caller_owned,&key,None)?;
                let compaction = compaction_handoff_status(&db, &repository, &key);
                let handoffs: Vec<Value> = list_handoffs(&db, Some(&key), 10)?
                    .into_iter()
                    .map(|h| h.to_json())
                    .collect();
                let roles: Vec<Value> = roles_pointing_at_target(&db, &key)?
                    .into_iter()
                    .map(|r| r.to_json())
                    .collect();
                Ok((
                    json!({
                        "projectId": key.0,
                        "sessionId": key.1,
                        "globalRef": create_global_session_ref(server_id, &key.0, &key.1),
                        "compactionPolicy": compaction,
                        "roles": roles,
                        "handoffs": handoffs,
                    }),
                    PostStep::None,
                ))
            }
            "preview" => {
                let (source_key, role_id) =
                    resolve_handoff_source(&db, &repository, server_id, &params_clone)?;
                authorize_handoff_caller(&db,&caller_owned,&source_key,None)?;
                let target_key = match (
                    text("toProjectId").or_else(|| text("targetProjectId")),
                    text("toSessionId").or_else(|| text("targetSessionId")),
                ) {
                    (Some(p), Some(s)) => Some((p, s)),
                    _ => None,
                };
                let compaction = compaction_handoff_status(&db, &repository, &source_key);
                let idle = coordinator_idle_state(&db, &repository, &source_key);
                let chief_key = crate::chief::read_record(&db).map(|r| r.key());
                let is_chief = chief_key.as_ref() == Some(&source_key);
                if is_chief {
                    return Ok((
                        json!({
                            "dryRun": true,
                            "roleKind": "chief",
                            "source": {
                                "projectId": source_key.0,
                                "sessionId": source_key.1,
                                "globalRef": create_global_session_ref(server_id, &source_key.0, &source_key.1),
                            },
                            "ownerControlledTransitionRequired": true,
                            "command": "ghostex chief handoff",
                            "compactionPolicy": compaction,
                            "quietNow": idle.idle,
                        }),
                        PostStep::None,
                    ));
                }
                let import_preview = if let Some(ref tk) = target_key {
                    // Exercise the same handoff-only checks as transfer, without
                    // persisting any import key or receipt during this dry run.
                    let mut preview_params = params_clone.clone();
                    for key in SERVER_PREPARED_HANDOFF_KEYS {
                        preview_params.remove(*key);
                    }
                    let opts = handoff_import_options(
                        &db,
                        &source_key,
                        &preview_params,
                        manager,
                        true,
                        Some("preview".into()),
                    );
                    let (val, _, _) = run_coordinator_import(
                        &run_state,
                        &db,
                        &repository,
                        &source_key,
                        tk,
                        &opts,
                    )?;
                    val
                } else {
                    // Self-contained dry-run inventory without requiring a pre-created target yet.
                    preview_without_target(&db, &repository, server_id, &source_key)?
                };
                let roles: Vec<Value> = roles_pointing_at_target(&db, &source_key)?
                    .into_iter()
                    .map(|r| r.to_json())
                    .collect();
                Ok((
                    json!({
                        "dryRun": true,
                        "roleId": role_id,
                        "roleKind": "coordinator",
                        "source": {
                            "serverId": server_id,
                            "projectId": source_key.0,
                            "sessionId": source_key.1,
                            "globalRef": create_global_session_ref(server_id, &source_key.0, &source_key.1),
                        },
                        "target": target_key.map(|tk| json!({
                            "serverId": server_id,
                            "projectId": tk.0,
                            "sessionId": tk.1,
                            "globalRef": create_global_session_ref(server_id, &tk.0, &tk.1),
                        })),
                        "quietNow": idle.idle,
                        "busyCoordinator": idle.busy_coordinator,
                        "busyThreadCount": idle.busy_threads.len(),
                        "compactionPolicy": compaction,
                        "roles": roles,
                        "preview": import_preview,
                    }),
                    PostStep::None,
                ))
            }
            "prepare" => {
                let (out, created_successor) =
                    crate::server::presentation_write(&run_state, &db, |events| {
                        let (source_key, role_id) =
                            resolve_handoff_source(&db, &repository, server_id, &params_clone)?;
                        let chief_key = crate::chief::read_record(&db).map(|r| r.key());
                        if chief_key.as_ref() == Some(&source_key) {
                            return Err(forbidden(
                                "The pinned Ghostex AI chat uses its own owner-controlled transition: run `ghostex chief handoff` from your own device.",
                            ));
                        }
                        let explicit_target = match (
                            text("toProjectId").or_else(|| text("targetProjectId")),
                            text("toSessionId").or_else(|| text("targetSessionId")),
                        ) {
                            (Some(p), Some(s)) => Some((p, s)),
                            _ => None,
                        };
                        authorize_handoff_caller(&db, &caller_owned, &source_key, None)?;
                        if !manager && explicit_target.is_some() {
                            return Err(forbidden(
                                "A coordinator can only hand off to a fresh successor of its own.",
                            ));
                        }
                        role_addresses::verify_local_target_ready(
                            &db,
                            &repository,
                            &source_key,
                            "coordinator",
                        )?;
                        let check = roles_pointing_at_target(&db, &source_key)?;
                        if role_id.as_ref().is_some_and(|rid| {
                            !check.iter().any(|r| {
                                &r.role_id == rid
                                    && r.role_kind == "coordinator"
                                    && r.target_server_id == server_id
                            })
                        }) {
                            return Err(forbidden(
                                "The source must own the selected role on this computer.",
                            ));
                        }
                        if let Some(id) = session_in_active_handoff(&db, &source_key) {
                            let existing = read_handoff(&db, &id)?
                                .ok_or_else(|| forbidden("Refresh the handoff."))?;
                            if existing.source_project_id == source_key.0
                                && existing.source_session_id == source_key.1
                                && existing.role_id == role_id
                                && explicit_target.as_ref().is_none_or(|t| {
                                    existing.target_project_id.as_ref() == Some(&t.0)
                                        && existing.target_session_id.as_ref() == Some(&t.1)
                                })
                            {
                                return Ok((existing.to_json(), None));
                            }
                            return Err(forbidden("This chat already has an open handoff."));
                        }
                        if read_coordinator(&db, &source_key.0, &source_key.1)?.is_none() {
                            return Err(DomainStateError::not_found(
                                "Source session is not a coordinator.",
                            ));
                        }
                        let mut created_successor: Option<SessionKey> = None;
                        let is_fresh_successor = explicit_target.is_none();
                        let mut model_fallback = None;
                        let mut approval_not_raised = None;
                        let (target_key, target_ref, target_title) = if let Some(tk) =
                            explicit_target
                        {
                            if tk.0 != source_key.0
                                || session_in_active_handoff(&db, &tk).is_some()
                            {
                                return Err(forbidden(
                                    "Choose an available coordinator in the same project.",
                                ));
                            }
                            role_addresses::verify_local_target_ready(
                                &db,
                                &repository,
                                &tk,
                                "coordinator",
                            )?;
                            if tk == source_key {
                                return Err(DomainStateError::bad_request(
                                    "Source and successor sessions must be different.",
                                ));
                            }
                            if read_coordinator(&db, &tk.0, &tk.1)?.is_none() {
                                return Err(DomainStateError::bad_request(
                                    "Target session is not registered as a coordinator.",
                                ));
                            }
                            if !is_coordinator_v2(&db, &tk) {
                                return Err(DomainStateError::bad_request(
                                    "Prepared successor must already be Coordinator v2 before handoff transfer.",
                                ));
                            }
                            if super::super::v2_rollout::is_v1_silenced(&db, &tk) {
                                return Err(DomainStateError::bad_request(
                                    "Target coordinator is silenced (retired or from a cancelled handoff). Choose an active coordinator or omit --to for a fresh successor.",
                                ));
                            }
                            let ts = repository.get_session(&tk.0, &tk.1)?.ok_or_else(|| {
                                DomainStateError::not_found("Target session does not exist.")
                            })?;
                            let title = ts
                                .get("title")
                                .and_then(Value::as_str)
                                .unwrap_or(&tk.1)
                                .to_string();
                            let tref = create_global_session_ref(server_id, &tk.0, &tk.1);
                            (tk, tref, title)
                        } else {
                            let prepared = create_final_v2_successor(
                                &run_state,
                                &db,
                                &repository,
                                &source_key,
                                text("title").as_deref(),
                            )?;
                            crate::server::queue_session_change(
                                events,
                                &repository,
                                &prepared.key.0,
                                &prepared.key.1,
                            )?;
                            created_successor = Some(prepared.key.clone());
                            model_fallback = prepared.model_fallback;
                            approval_not_raised = prepared.approval_not_raised;
                            (prepared.key, prepared.global_ref, prepared.title)
                        };
                        let carry_v2_state =
                            is_coordinator_v2(&db, &source_key) && (is_fresh_successor || manager);
                        let mut stored_options = params_clone.clone();
                        for key in SERVER_PREPARED_HANDOFF_KEYS {
                            stored_options.remove(*key);
                        }
                        stored_options.insert("freshSuccessor".into(), json!(is_fresh_successor));
                        stored_options.insert("carryV2State".into(), json!(carry_v2_state));
                        if let Some(ref fb) = model_fallback {
                            stored_options.insert("modelFallback".into(), json!(fb));
                        }
                        if let Some(ref notice) = approval_not_raised {
                            stored_options.insert("approvalNotRaised".into(), json!(notice));
                        }
                        let now = now_iso();
                        let handoff_id =
                            format!("ho_{}", &Uuid::new_v4().simple().to_string()[..12]);
                        let source_ref =
                            create_global_session_ref(server_id, &source_key.0, &source_key.1);
                        let rec = RoleHandoffRecord {
                            handoff_id: handoff_id.clone(),
                            role_id,
                            role_kind: "coordinator".to_string(),
                            source_server_id: server_id.to_string(),
                            source_project_id: source_key.0.clone(),
                            source_session_id: source_key.1.clone(),
                            source_global_ref: source_ref,
                            target_server_id: Some(server_id.to_string()),
                            target_project_id: Some(target_key.0.clone()),
                            target_session_id: Some(target_key.1.clone()),
                            target_global_ref: Some(target_ref.clone()),
                            state: "preparing".to_string(),
                            options_json: Value::Object(stored_options),
                            receipt_json: json!({}),
                            unresolved_count: 0,
                            acknowledged_at: None,
                            acknowledged_by: None,
                            committed_at: None,
                            created_by: Some(caller_owned.kind().to_string()),
                            created_at: now.clone(),
                            updated_at: now,
                        };
                        write_handoff(&db, &rec)?;
                        let mut out = rec.to_json();
                        out["targetTitle"] = json!(target_title);
                        out["targetVersion"] = json!("v2");
                        out["targetRelease"] =
                            json!(latest_release(CoordinatorVersion::V2).to_string());
                        out["oldOwnerStillReachable"] = json!(true);
                        out["carryV2State"] = json!(carry_v2_state);
                        if let Some(ref fb) = model_fallback {
                            out["modelFallback"] = json!(fb);
                        }
                        if let Some(ref notice) = approval_not_raised {
                            out["approvalNotRaised"] = json!(notice);
                        }
                        Ok((out, created_successor))
                    })?;
                if let Some(new_key) = created_successor {
                    crate::server::session_change_committed(
                        &run_state,
                        &repository,
                        &new_key.0,
                        &new_key.1,
                    );
                }
                Ok((out, PostStep::None))
            }
            "transfer" | "resume" => {
                // Before any lock: it reads the old coordinator's transcript.
                if let Some(rec) = text("handoffId").and_then(|id| read_handoff(&db, &id).ok()?) {
                    crate::session_chat_open_questions::index_only(
                        &run_state,
                        &rec.source_project_id,
                        &rec.source_session_id,
                    );
                }
                // Canonical lock order: session_needs_you::write_lock() ->
                // presentation_event_sequence -> SQLite BEGIN IMMEDIATE (presentation_write).
                let needs_you_lock = crate::session_needs_you::write_lock();
                let threads_guard = records::CoordinatorThreadsWriteGuard::new();
                let remote_threads_guard = remote_threads::RemoteThreadsWriteGuard::new();
                let (mut out, post_step, mut import_post) =
                    crate::server::presentation_write(&run_state, &db, |events| {
                        let hid = text("handoffId").ok_or_else(|| {
                            DomainStateError::bad_request(
                                "Pass `handoffId` to transfer or resume.",
                            )
                        })?;
                        let mut rec = read_handoff(&db, &hid)?.ok_or_else(|| {
                            DomainStateError::not_found(format!("No handoff {hid}."))
                        })?;

                        let source_key =
                            (rec.source_project_id.clone(), rec.source_session_id.clone());
                        let (Some(tp), Some(ts)) = (
                            rec.target_project_id.clone(),
                            rec.target_session_id.clone(),
                        ) else {
                            return Err(DomainStateError::bad_request(
                                "Handoff has no prepared successor yet. Run `prepare` first.",
                            ));
                        };
                        let target_key = (tp, ts);
                        authorize_handoff_caller(
                            &db,
                            &caller_owned,
                            &source_key,
                            Some(&target_key),
                        )?;
                        if rec.state == "committed" {
                            return Ok((
                                rec.to_json(),
                                PostStep::None,
                                ImportPostCommit::default(),
                            ));
                        }
                        if rec.state == "cancelled" {
                            return Err(DomainStateError::bad_request(format!(
                                "Handoff {hid} was cancelled. Run `prepare` to start a new handoff."
                            )));
                        }
                        authorize_handoff_caller(&db, &caller_owned, &source_key, None)?;
                        role_addresses::verify_local_target_ready(
                            &db,
                            &repository,
                            &target_key,
                            "coordinator",
                        )?;
                        if !is_coordinator_v2(&db, &target_key) {
                            return Err(forbidden("The successor must be on v2."));
                        }
                        if super::super::v2_rollout::is_v1_silenced(&db, &target_key) {
                            return Err(forbidden(
                                "The target coordinator is silenced (retired or from a cancelled handoff).",
                            ));
                        }

                        // Merge stored prepare options with any explicit transfer/resume overrides,
                        // keeping server-computed prepare flags immutable.
                        if params_clone.get("includeSleeping") == Some(&Value::Bool(true))
                            && params_clone.get("skipSleeping") == Some(&Value::Bool(true))
                        {
                            return Err(forbidden(
                                "Choose whether to include or skip sleeping threads.",
                            ));
                        }
                        let mut merged_params = rec
                            .options_json
                            .as_object()
                            .cloned()
                            .unwrap_or_default();
                        // Note positions can change between calls. Approval is bound to
                        // this transfer only. Resuming does not select the same index again.
                        merged_params.remove("carryNotes");
                        merged_params.remove("carryNotesRef");
                        for (k, v) in &params_clone {
                            if !SERVER_PREPARED_HANDOFF_KEYS.contains(&k.as_str()) {
                                merged_params.insert(k.clone(), v.clone());
                            }
                        }
                        if params_clone.get("includeSleeping") == Some(&Value::Bool(true)) {
                            merged_params.remove("skipSleeping");
                        }
                        rec.options_json = Value::Object(merged_params.clone());
                        rec.options_json.as_object_mut().unwrap().remove("carryNotes");
                        rec.options_json
                            .as_object_mut()
                            .unwrap()
                            .remove("carryNotesRef");
                        let opts = handoff_import_options(
                            &db,
                            &source_key,
                            &merged_params,
                            manager,
                            false,
                            Some(hid.clone()),
                        );
                        let (import_val, _, mut moved_remote, import_post) =
                            run_coordinator_import_in_transaction(
                                &run_state,
                                &db,
                                &repository,
                                &source_key,
                                &target_key,
                                &opts,
                                Some(events),
                                Some(&needs_you_lock),
                            )?;

                        reconcile_receipt(
                            &db,
                            &mut rec,
                            &import_val,
                            &source_key,
                            &target_key,
                            &mut moved_remote,
                        )?;
                        if let Some(new_map) =
                            import_val.get("itemNumberMap").and_then(Value::as_object)
                        {
                            if !new_map.is_empty() {
                                if let Some(opts_obj) = rec.options_json.as_object_mut() {
                                    let entry = opts_obj
                                        .entry("itemNumberMap".to_string())
                                        .or_insert_with(|| Value::Object(Map::new()));
                                    if let Some(saved_map) = entry.as_object_mut() {
                                        for (old_k, new_v) in new_map {
                                            saved_map.insert(old_k.clone(), new_v.clone());
                                        }
                                    }
                                }
                            }
                        }
                        rec.state = "transferred".into();
                        rec.acknowledged_at = None;
                        rec.acknowledged_by = None;
                        rec.updated_at = now_iso();
                        write_handoff(&db, &rec)?;
                        let mut out = rec.to_json();
                        out["import"] = import_val;
                        out["oldOwnerStillReachable"] = json!(rec.state != "committed");
                        Ok((
                            out,
                            if moved_remote.is_empty() {
                                PostStep::None
                            } else {
                                PostStep::SyncRemoteAndSave {
                                    handoff_id: hid,
                                    moved_remote_threads: moved_remote,
                                }
                            },
                            import_post,
                        ))
                    })?;
                drop(threads_guard);
                drop(remote_threads_guard);
                import_post.apply_under_needs_you_lock(&run_state, &db, out.get_mut("import"));
                drop(needs_you_lock);
                import_post.apply_after_commit(&run_state, &db, &repository, out.get_mut("import"));
                Ok((out, post_step))
            }
            "ack" => {
                let tx = rusqlite::Transaction::new_unchecked(
                    &db,
                    rusqlite::TransactionBehavior::Immediate,
                )
                .map_err(sql_error)?;
                let hid = text("handoffId").ok_or_else(|| {
                    DomainStateError::bad_request("Pass `handoffId` to acknowledge.")
                })?;
                let mut rec = read_handoff(&db, &hid)?
                    .ok_or_else(|| DomainStateError::not_found(format!("No handoff {hid}.")))?;
                let target_key = match (&rec.target_project_id, &rec.target_session_id) {
                    (Some(p), Some(s)) => Some((p.clone(), s.clone())),
                    _ => None,
                };
                let target = target_key
                    .as_ref()
                    .ok_or_else(|| forbidden("No successor to acknowledge."))?;
                if !matches!(&caller_owned,Principal::Session{project_id,session_id,role:SessionRole::Coordinator} if project_id==&target.0 && session_id==&target.1) {
                    return Err(forbidden("Run ack from the prepared successor chat."));
                }
                if matches!(rec.state.as_str(), "acknowledged" | "committed") {
                    tx.commit().map_err(sql_error)?;
                    return Ok((rec.to_json(), PostStep::None));
                }
                role_addresses::verify_local_target_ready(&db, &repository, target, "coordinator")?;
                if rec.receipt_json.get("syncAttempt").is_some() {
                    return Err(forbidden("Retry the remote thread sync with resume."));
                }
                if !matches!(rec.state.as_str(), "transferred" | "acknowledged" | "committed") {
                    return Err(DomainStateError::bad_request(format!(
                        "Cannot acknowledge handoff {hid} in state `{}`. Run `transfer` first.",
                        rec.state
                    )));
                }
                let now = now_iso();
                rec.acknowledged_at = Some(now.clone());
                rec.acknowledged_by = Some(match &caller_owned {
                    Principal::Session {
                        project_id,
                        session_id,
                        ..
                    } => create_global_session_ref(server_id, project_id, session_id),
                    other => other.kind().to_string(),
                });
                if rec.state != "committed" {
                    rec.state = "acknowledged".to_string();
                }
                rec.updated_at = now;
                write_handoff(&db, &rec)?;
                tx.commit().map_err(sql_error)?;
                Ok((rec.to_json(), PostStep::None))
            }
            "commit" => {
                // Before any lock: the re-check below reads the old coordinator's transcript.
                if let Some(rec) = text("handoffId").and_then(|id| read_handoff(&db, &id).ok()?) {
                    crate::session_chat_open_questions::index_only(
                        &run_state,
                        &rec.source_project_id,
                        &rec.source_session_id,
                    );
                }
                let (out, post_step, delta_keys) =
                    crate::server::presentation_write(&run_state, &db, |events| {
                        let hid = text("handoffId").ok_or_else(|| {
                            DomainStateError::bad_request("Pass `handoffId` to commit.")
                        })?;
                        let mut rec = read_handoff(&db, &hid)?.ok_or_else(|| {
                            DomainStateError::not_found(format!("No handoff {hid}."))
                        })?;

                        let source_key =
                            (rec.source_project_id.clone(), rec.source_session_id.clone());
                        let (Some(tp), Some(ts)) = (
                            rec.target_project_id.clone(),
                            rec.target_session_id.clone(),
                        ) else {
                            return Err(DomainStateError::bad_request(
                                "Handoff has no successor to commit.",
                            ));
                        };
                        let target_key = (tp, ts);
                        authorize_handoff_caller(
                            &db,
                            &caller_owned,
                            &source_key,
                            Some(&target_key),
                        )?;

                        if rec.state == "committed" {
                            return Ok((rec.to_json(), PostStep::None, Vec::new()));
                        }
                        if !matches!(rec.state.as_str(), "transferred" | "acknowledged")
                            || rec.receipt_json.get("syncAttempt").is_some()
                        {
                            return Err(forbidden(
                                "Finish the transfer and reconcile remote threads before committing.",
                            ));
                        }
                        role_addresses::verify_local_target_ready(
                            &db,
                            &repository,
                            &target_key,
                            "coordinator",
                        )?;
                        if !is_coordinator_v2(&db, &target_key) {
                            return Err(forbidden("The successor must be on v2."));
                        }
                        if super::super::v2_rollout::is_v1_silenced(&db, &target_key) {
                            return Err(forbidden(
                                "The target coordinator is silenced (retired or from a cancelled handoff).",
                            ));
                        }
                        let force_ack = params_clone
                            .get("forceAck")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                            && own;
                        if rec.state != "acknowledged" && !force_ack {
                            return Err(DomainStateError::bad_request(format!(
                                "Handoff {hid} must be acknowledged by the successor before commit (current state: `{}`). Run `ghostex coordinator handoff ack {hid}`.",
                                rec.state
                            )));
                        }
                        let sending: bool = db
                            .query_row(
                                "SELECT EXISTS (SELECT 1 FROM session_chat_send_requests WHERE projectId=?1 AND sessionId=?2 AND state='sending'
                                 AND updatedAtMs>?3 AND endpoint IN ('/api/sendSessionChatMessage','/api/queueSessionChatPrompt','queuedPromptDelivery'))",
                                params![
                                    source_key.0,
                                    source_key.1,
                                    chrono::Utc::now().timestamp_millis() - 86400000
                                ],
                                |r| r.get(0),
                            )
                            .map_err(sql_error)?;
                        if sending {
                            return Err(forbidden(
                                "The original chat has an unconfirmed delivery. Settle it before committing.",
                            ));
                        }
                        let previous = receipt_from(&rec.receipt_json)?;
                        if previous.blocked.iter().any(|r| {
                            matches!(
                                r.reason.as_str(),
                                "peerOffline"
                                    | "peerSyncPending"
                                    | "pendingOriginalDelivery"
                                    | "activeTaskWait"
                            )
                        }) {
                            return Err(forbidden(
                                "Settle pending deliveries, waits and offline peers, then resume before committing.",
                            ));
                        }
                        // Reconcile again under the same write transaction as the cutover.
                        // A message, report or question may have arrived after the last transfer.
                        let options = handoff_import_options(
                            &db,
                            &source_key,
                            rec.options_json
                                .as_object()
                                .ok_or_else(|| forbidden("Missing handoff settings."))?,
                            manager,
                            true,
                            Some(hid.clone()),
                        );
                        let (pending, _, _, _) = run_coordinator_import_in_transaction(
                            &run_state,
                            &db,
                            &repository,
                            &source_key,
                            &target_key,
                            &options,
                            None,
                            None,
                        )?;
                        let fresh = receipt_from(&pending["receipt"])?;
                        if !fresh.moved.is_empty()
                            || fresh.blocked.iter().chain(&fresh.skipped).any(|r| {
                                !previous.blocked.iter().chain(&previous.skipped).any(|p| {
                                    p.kind == r.kind
                                        && p.id == r.id
                                        && p.reason == r.reason
                                        && p.owner == r.owner
                                })
                            })
                        {
                            return Err(forbidden(
                                "Work changed since transfer. Run resume, then acknowledge the updated receipt.",
                            ));
                        }
                        let accept_unresolved = params_clone
                            .get("acceptUnresolved")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if rec.unresolved_count > 0 && !(accept_unresolved && own) {
                            return Err(DomainStateError::bad_request(format!(
                                "Handoff {hid} still has {} blocked/unresolved item(s). Resolve via `resume` or pass `--accept-unresolved` to commit with explicit follow-up owners.",
                                rec.unresolved_count
                            )));
                        }
                        let target_session = repository
                            .get_session(&target_key.0, &target_key.1)?
                            .ok_or_else(|| {
                                DomainStateError::not_found("Successor session no longer exists.")
                            })?;
                        let target_lifecycle = effective_lifecycle_state(&target_session);
                        if !matches!(target_lifecycle.as_str(), "running" | "sleeping") {
                            return Err(DomainStateError::bad_request(format!(
                                "Successor session is {target_lifecycle}; cannot commit handoff until successor is open."
                            )));
                        }

                        // Transfer main coordinator status if source held it.
                        let changed_main = if main_coordinator_of(&db, &repository, &source_key.0)
                            .as_ref()
                            == Some(&source_key)
                        {
                            hand_over_main_coordinator(&db, &repository, &source_key, &target_key)?
                        } else {
                            Vec::new()
                        };

                        // Update stable role addresses atomically after successor readiness + ack.
                        let updated_roles = repoint_roles_for_handoff(
                            &db,
                            &rec.source_server_id,
                            &source_key,
                            rec.target_server_id.as_deref().unwrap_or(server_id),
                            &target_key,
                            Some(&hid),
                            rec.role_id.as_deref(),
                        )?;

                        // Repoint automations explicitly targeting the source coordinator in the
                        // same commit transaction when carrying full v2 state.
                        let moved_automations: Vec<Value> = if options.automations_move_on_commit {
                            let target_title = target_session
                                .get("title")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            crate::automations::repoint_automations_reporting_to_session(
                                &db,
                                (&source_key.0, &source_key.1),
                                (&target_key.0, &target_key.1),
                                target_title,
                            )?
                            .into_iter()
                            .map(|(id, name)| json!({ "id": id, "name": name }))
                            .collect()
                        } else {
                            Vec::new()
                        };

                        let now = now_iso();
                        rec.state = "committed".to_string();
                        if force_ack && rec.acknowledged_at.is_none() {
                            rec.acknowledged_by = Some("ownerOverride".into());
                        }
                        rec.committed_at = Some(now.clone());
                        rec.updated_at = now.clone();
                        if !moved_automations.is_empty() {
                            rec.receipt_json["movedAutomations"] = json!(moved_automations);
                        }
                        write_handoff(&db, &rec)?;

                        // Silence source coordinator so late supervisor sweeps never wake it and
                        // mark it cleanly retired for archive cleanup.
                        let mut store = read_rollout_store(&db);
                        let src_map_key = format!("{}:{}", source_key.0, source_key.1);
                        store.silenced.insert(src_map_key, now.clone());
                        write_rollout_store(&db, &store)?;

                        let mut delta_keys = vec![source_key.clone(), target_key.clone()];
                        for key in changed_main {
                            if !delta_keys.contains(&key) {
                                delta_keys.push(key);
                            }
                        }
                        for (pid, sid) in &delta_keys {
                            crate::server::queue_session_change(events, &repository, pid, sid)?;
                        }

                        let source_running = repository
                            .get_session(&source_key.0, &source_key.1)
                            .ok()
                            .flatten()
                            .is_some_and(|s| effective_lifecycle_state(&s) == "running");
                        let target_ref = rec.target_global_ref.clone().unwrap_or_else(|| {
                            create_global_session_ref(server_id, &target_key.0, &target_key.1)
                        });
                        let old_note = OldCoordinatorNote {
                            source_key,
                            source_running,
                            text: format!(
                                "Ghostex verified handoff {hid} committed: your work and role routing now belong to {target_ref}. Stop taking new work; any late message or report will route to the successor. No action needed."
                            ),
                            send_request_id: format!("role-handoff-commit-{hid}"),
                        };

                        let mut out = rec.to_json();
                        out["updatedRoles"] = json!(updated_roles);
                        out["movedAutomations"] = json!(moved_automations);
                        out["routingActive"] = json!(true);
                        Ok((out, PostStep::DeliverOldNote(old_note), delta_keys))
                    })?;
                if !delta_keys.is_empty() {
                    for (pid, sid) in &delta_keys {
                        crate::server::session_change_committed(&run_state, &repository, pid, sid);
                    }
                    for (pid, sid) in refresh_coordinator_panels(&db, &repository) {
                        crate::server::republish_session_chat(&run_state, &pid, &sid);
                    }
                }
                Ok((out, post_step))
            }
            "cancel" | "undo" => {
                // Before any lock: index the target's open questions if we will reverse a transfer.
                if let Some(rec) = text("handoffId").and_then(|id| read_handoff(&db, &id).ok()?) {
                    if matches!(rec.state.as_str(), "transferred" | "acknowledged") {
                        if let (Some(tp), Some(ts)) =
                            (&rec.target_project_id, &rec.target_session_id)
                        {
                            crate::session_chat_open_questions::index_only(&run_state, tp, ts);
                        }
                    }
                }
                let needs_you_lock = crate::session_needs_you::write_lock();
                let threads_guard = records::CoordinatorThreadsWriteGuard::new();
                let remote_threads_guard = remote_threads::RemoteThreadsWriteGuard::new();
                let (mut out, post_step, mut import_post) =
                    crate::server::presentation_write(&run_state, &db, |events| {
                        let hid = text("handoffId").ok_or_else(|| {
                            DomainStateError::bad_request("Pass `handoffId` to cancel.")
                        })?;
                        let mut rec = read_handoff(&db, &hid)?.ok_or_else(|| {
                            DomainStateError::not_found(format!("No handoff {hid}."))
                        })?;
                        let source_key =
                            (rec.source_project_id.clone(), rec.source_session_id.clone());
                        let target_key = rec
                            .target_project_id
                            .clone()
                            .zip(rec.target_session_id.clone());
                        authorize_handoff_caller(
                            &db,
                            &caller_owned,
                            &source_key,
                            target_key.as_ref(),
                        )?;
                        if rec.state == "committed" {
                            return Err(forbidden(
                                "A committed handoff cannot be cancelled.",
                            ));
                        }
                        if rec.state == "cancelled" {
                            return Ok((
                                rec.to_json(),
                                PostStep::None,
                                ImportPostCommit::default(),
                            ));
                        }
                        let mut restored_items = 0usize;
                        let mut moved_remote = Vec::new();
                        let mut import_post = ImportPostCommit::default();
                        let mut successor_note: Option<OldCoordinatorNote> = None;
                        let now = now_iso();
                        let was_transferred =
                            matches!(rec.state.as_str(), "transferred" | "acknowledged");
                        let fresh_successor = rec
                            .options_json
                            .get("freshSuccessor")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if was_transferred {
                            let Some(ref tk) = target_key else {
                                return Err(DomainStateError::bad_request(
                                    "Transferred handoff is missing its successor target.",
                                ));
                            };
                            if !fresh_successor {
                                return Err(DomainStateError::bad_request(
                                    "Cannot automatically undo a transfer into a pre-existing coordinator; only a fresh-successor handoff can be cancelled after transfer.",
                                ));
                            }
                            let dest_to_src: std::collections::HashMap<i64, i64> = rec
                                .options_json
                                .get("itemNumberMap")
                                .and_then(Value::as_object)
                                .map(|obj| {
                                    obj.iter()
                                        .filter_map(|(old_k, new_v)| {
                                            Some((new_v.as_i64()?, old_k.parse::<i64>().ok()?))
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            // 1. Reverse-import asks, Live pages, threads, coming pages, and
                            //    reminders FIRST while source's transferred work items are still
                            //    dropped, so original Q<n> tags stay free and any tag collision
                            //    produces a `tagRemaps` map applied to restored items right after.
                            let reverse_opts = ImportOptions {
                                dry_run: false,
                                include_sleeping: true,
                                skip_sleeping: false,
                                no_page: true,
                                no_note: true,
                                include_parked: true,
                                carry_notes: Vec::new(),
                                carry_notes_ref: false,
                                handoff_id: None,
                                transfer_pending: true,
                                carry_v2_state: false,
                                preserve_work_numbers: true,
                                automations_move_on_commit: false,
                                model_fallback: None,
                                approval_not_raised: None,
                                allow_v1_dest_on_cancel: true,
                                skip_later_conversions: true,
                                cancel_restore: true,
                                fill_only_empty_v2_state: false,
                                cancel_item_number_map: dest_to_src.clone(),
                                merge_into_main: false,
                            };
                            let (rev_val, _, rev_remote, rev_post) =
                                run_coordinator_import_in_transaction(
                                    &run_state,
                                    &db,
                                    &repository,
                                    tk,
                                    &source_key,
                                    &reverse_opts,
                                    Some(events),
                                    Some(&needs_you_lock),
                                )?;
                            let tag_remap: std::collections::HashMap<String, String> = rev_val
                                .get("tagRemaps")
                                .and_then(Value::as_object)
                                .map(|obj| {
                                    obj.iter()
                                        .filter_map(|(k, v)| {
                                            Some((k.to_ascii_uppercase(), v.as_str()?.to_string()))
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            // 2. Restore open work items using the persisted old->new number map
                            //    and `tag_remap`, keeping original item numbers, parents, W<n>
                            //    waits, Q<n> asks/waits, and R<n> request links aligned.
                            restored_items =
                                super::super::work_requests::restore_transferred_items_on_cancel(
                                    &db,
                                    &source_key,
                                    tk,
                                    &dest_to_src,
                                    &tag_remap,
                                    &now,
                                )?;
                            moved_remote = rev_remote;
                            import_post = rev_post;
                        }
                        // Silence a freshly prepared successor on cancel and send it a stop note
                        // so it does not keep acting on copied rules/settings.
                        if fresh_successor {
                            if let Some(ref tk) = target_key {
                                let mut store = read_rollout_store(&db);
                                store
                                    .silenced
                                    .insert(format!("{}:{}", tk.0, tk.1), now.clone());
                                write_rollout_store(&db, &store)?;
                                let target_running = repository
                                    .get_session(&tk.0, &tk.1)
                                    .ok()
                                    .flatten()
                                    .is_some_and(|s| effective_lifecycle_state(&s) == "running");
                                successor_note = Some(OldCoordinatorNote {
                                    source_key: tk.clone(),
                                    source_running: target_running,
                                    text: format!(
                                        "Ghostex handoff {hid} was cancelled: open work returned to {}. Stop taking new work here. No action needed.",
                                        rec.source_global_ref
                                    ),
                                    send_request_id: format!("role-handoff-cancel-{hid}"),
                                });
                            }
                        }
                        db.execute(
                            "DELETE FROM handoff_imported_items WHERE handoffId = ?1",
                            params![hid],
                        )
                        .map_err(sql_error)?;
                        rec.state = "cancelled".to_string();
                        rec.unresolved_count = 0;
                        rec.acknowledged_at = None;
                        rec.acknowledged_by = None;
                        rec.updated_at = now;
                        write_handoff(&db, &rec)?;
                        crate::server::queue_session_change(
                            events,
                            &repository,
                            &source_key.0,
                            &source_key.1,
                        )?;
                        if let Some(ref tk) = target_key {
                            crate::server::queue_session_change(
                                events,
                                &repository,
                                &tk.0,
                                &tk.1,
                            )?;
                        }
                        let mut out = rec.to_json();
                        out["restoredWorkItems"] = json!(restored_items);
                        out["cancelled"] = json!(true);
                        out["successorSilenced"] = json!(fresh_successor && target_key.is_some());
                        out["successorEditsNotCarriedBack"] = json!(was_transferred);
                        if was_transferred {
                            let target_label = rec
                                .target_global_ref
                                .as_deref()
                                .unwrap_or("the cancelled successor");
                            out["note"] = json!(format!(
                                "Open work, threads, asks, Live pages, and reminders returned to {}. Anything newly added in the successor ({target_label}) before cancel (notes, goal, standing rules, Control panel edits, or new user requests) stays in the cancelled successor and was not brought back.",
                                rec.source_global_ref
                            ));
                        }
                        let post_step = if moved_remote.is_empty() && successor_note.is_none() {
                            PostStep::None
                        } else {
                            PostStep::CancelFollowup {
                                moved_remote_threads: moved_remote,
                                successor_note,
                            }
                        };
                        Ok((out, post_step, import_post))
                    })?;
                drop(threads_guard);
                drop(remote_threads_guard);
                import_post.apply_under_needs_you_lock(&run_state, &db, None);
                drop(needs_you_lock);
                import_post.apply_after_commit(&run_state, &db, &repository, None);
                for (pid, sid) in refresh_coordinator_panels(&db, &repository) {
                    crate::server::republish_session_chat(&run_state, &pid, &sid);
                }
                Ok((out, post_step))
            }
            other => Err(DomainStateError::bad_request(format!(
                "Unknown roleHandoff op `{other}`. Use preview, prepare, transfer, ack, commit, resume, cancel, status, or list."
            ))),
        }
    };
    let step_res = tokio::task::spawn_blocking(run).await;

    let (mut result, post) = match step_res {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => return fail(err),
        Err(err) => {
            return fail(DomainStateError {
                code: "internalError",
                message: format!("Role handoff task failed: {err}"),
            });
        }
    };

    match post {
        PostStep::None => {}
        PostStep::DeliverOldNote(note) => {
            let status = deliver_old_coordinator_note(state, note).await;
            result["oldOwnerNotified"] = json!(status);
        }
        PostStep::CancelFollowup {
            moved_remote_threads,
            successor_note,
        } => {
            if !moved_remote_threads.is_empty() {
                let mut synced = 0usize;
                for moved in moved_remote_threads {
                    if crate::server::sync_moved_remote_thread_peer(moved).await {
                        synced += 1;
                    }
                }
                result["remotePeersRestored"] = json!(synced);
            }
            if let Some(note) = successor_note {
                let status = deliver_old_coordinator_note(state, note).await;
                result["successorNotified"] = json!(status);
            }
        }
        PostStep::SyncRemoteAndSave {
            handoff_id,
            moved_remote_threads,
        } => {
            let mut synced = 0usize;
            let mut offline_entries: Vec<ReceiptEntry> = Vec::new();
            let dest_ref = result
                .pointer("/target/globalRef")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            for moved in moved_remote_threads {
                let thread_ref =
                    create_global_session_ref(&moved.key.0, &moved.key.1, &moved.key.2);
                let ok = crate::server::sync_moved_remote_thread_peer(moved).await;
                if ok {
                    synced += 1;
                } else {
                    offline_entries.push(ReceiptEntry {
                        kind: "remoteThread".to_string(),
                        id: thread_ref.clone(),
                        title: thread_ref,
                        state: Some("peerOffline".to_string()),
                        reason: "peerOffline".to_string(),
                        owner: dest_ref.clone(),
                        recoverable: true,
                        target_ref: Some(dest_ref.clone()),
                    });
                }
            }
            result["remotePeersSynced"] = json!(synced);
            result["remotePeersUnsynced"] = json!(offline_entries.len());
            let state_paths = state.paths.clone();
            let sync_id = result["receipt"]["syncAttempt"].clone();
            let finished = tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&state_paths)
                    .map_err(|e| DomainStateError::corrupt_state(e.to_string()))?;
                let tx = rusqlite::Transaction::new_unchecked(
                    &db,
                    rusqlite::TransactionBehavior::Immediate,
                )
                .map_err(sql_error)?;
                let mut rec = read_handoff(&tx, &handoff_id)?
                    .ok_or_else(|| forbidden("Handoff unavailable."))?;
                if rec.receipt_json["syncAttempt"] != sync_id || sync_id.is_null() {
                    return Err(forbidden("A newer receipt exists. Check handoff status."));
                }
                let mut receipt = receipt_from(&rec.receipt_json)?;
                receipt.blocked.retain(|e| e.reason != "peerSyncPending");
                receipt.blocked.extend(offline_entries);
                rec.unresolved_count = receipt.blocked.len();
                rec.receipt_json = receipt.to_json();
                rec.updated_at = now_iso();
                write_handoff(&tx, &rec)?;
                tx.commit().map_err(sql_error)?;
                Ok::<_, DomainStateError>(rec)
            })
            .await;
            let saved = match finished {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => return fail(e),
                Err(_) => return fail(forbidden("Check handoff status and resume remote sync.")),
            };
            result["unresolvedCount"] = json!(saved.unresolved_count);
            result["receipt"] = saved.receipt_json;
            result["updatedAt"] = json!(saved.updated_at);
        }
    }
    if let Some(import) = result.get("import").and_then(Value::as_object).cloned() {
        let mut import = import;
        import.insert("receipt".into(), result["receipt"].clone());
        result["import"] = Value::Object(import);
    }

    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

fn receipt_from(value: &Value) -> Result<TransferReceipt, DomainStateError> {
    serde_json::from_value(value.clone())
        .map_err(|_| forbidden("The saved transfer receipt could not be verified."))
}

// Save the full inventory and the exact pending peer set before releasing the SQL lock.
// A restart can resume just those peers. An earlier response cannot clear a later attempt.
fn reconcile_receipt(
    db: &Connection,
    rec: &mut RoleHandoffRecord,
    import: &Value,
    source: &SessionKey,
    target: &SessionKey,
    moved: &mut Vec<MovedRemoteThread>,
) -> Result<(), DomainStateError> {
    let mut current = receipt_from(&import["receipt"])?;
    let mut seen: HashSet<_> = current
        .moved
        .iter()
        .chain(&current.already_owned)
        .chain(&current.skipped)
        .chain(&current.blocked)
        .map(|item| (item.kind.clone(), item.id.clone()))
        .collect();
    if rec.state != "preparing" {
        let old = receipt_from(&rec.receipt_json)?;
        for mut row in old.moved.into_iter().chain(old.already_owned) {
            if seen.insert((row.kind.clone(), row.id.clone())) {
                row.reason = "previouslyMoved".into();
                current.already_owned.push(row);
            }
        }
        let peers = list_remote_threads_for(db, target)?;
        for row in old
            .blocked
            .into_iter()
            .filter(|r| matches!(r.reason.as_str(), "peerOffline" | "peerSyncPending"))
        {
            if let Some(peer) = peers.iter().find(|p| p.global_ref() == row.id) {
                if !moved.iter().any(|m| m.key == peer.key()) {
                    moved.push(MovedRemoteThread {
                        key: peer.key(),
                        previous_coordinator: source.clone(),
                        coordinator: target.clone(),
                    });
                }
            } else {
                current.blocked.push(row);
            }
        }
    }
    for remote in moved.iter() {
        let id = create_global_session_ref(&remote.key.0, &remote.key.1, &remote.key.2);
        current.blocked.push(ReceiptEntry {
            kind: "remoteThread".into(),
            id: id.clone(),
            title: id,
            state: Some("pending".into()),
            reason: "peerSyncPending".into(),
            owner: rec
                .target_global_ref
                .clone()
                .unwrap_or_else(|| rec.source_global_ref.clone()),
            recoverable: true,
            target_ref: rec.target_global_ref.clone(),
        });
    }
    rec.unresolved_count = current.blocked.len();
    rec.receipt_json = current.to_json();
    if !moved.is_empty() {
        rec.receipt_json["syncAttempt"] = json!(Uuid::new_v4().to_string());
    }
    Ok(())
}

fn resolve_handoff_source(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<(SessionKey, Option<String>), DomainStateError> {
    let text = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let mut role_id = text("roleId");
    if let Some(role_addr) = text("roleAddress").or_else(|| text("role")) {
        let mut q = Map::new();
        q.insert("address".into(), json!(role_addr));
        if let Some(pid) = text("projectId") {
            q.insert("projectId".into(), json!(pid));
        }
        let resolved = resolve_role_query(db, repository, server_id, &q)?;
        if resolved["targetServerId"] != server_id {
            return Err(forbidden("Use the computer hosting this role."));
        }
        let rid = resolved
            .get("roleId")
            .and_then(Value::as_str)
            .map(str::to_string);
        if role_id.is_none() {
            role_id = rid;
        }
        if text("fromProjectId").is_none() && text("projectId").is_none() {
            let tp = resolved
                .get("targetProjectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let ts = resolved
                .get("targetSessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if !tp.is_empty() && !ts.is_empty() {
                return Ok(((tp, ts), role_id));
            }
        }
    } else if let Some(ref rid) = role_id {
        if let Some(role) = read_role_by_id(db, rid)? {
            if text("fromProjectId").is_none() && text("projectId").is_none() {
                return Ok(((role.target_project_id, role.target_session_id), role_id));
            }
        }
    }
    let (Some(pid), Some(sid)) = (
        text("fromProjectId").or_else(|| text("projectId")),
        text("fromSessionId").or_else(|| text("sessionId")),
    ) else {
        return Err(DomainStateError::bad_request(
            "Pass fromProjectId + fromSessionId (or role / roleAddress).",
        ));
    };
    let key = (pid, sid);
    if role_id.is_none() {
        role_id = roles_pointing_at_target(db, &key)?
            .into_iter()
            .next()
            .map(|r| r.role_id);
    }
    Ok((key, role_id))
}

fn preview_without_target(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    source_key: &SessionKey,
) -> Result<Value, DomainStateError> {
    let items = work::list_work_items(db, source_key)?;
    let open_items = items
        .iter()
        .filter(|it| it.dropped_at.is_none() && it.finished_at.is_none() && it.status != "finished")
        .count();
    let finished_items = items
        .iter()
        .filter(|it| {
            it.dropped_at.is_none() && (it.finished_at.is_some() || it.status == "finished")
        })
        .count()
        + super::super::work_requests::list_archived_items(db, source_key)
            .map(|a| a.len())
            .unwrap_or(0);
    let is_v2_source = is_coordinator_v2(db, source_key);
    let automations_reporting =
        crate::automations::list_automations_reporting_to_session(db, &source_key.0, &source_key.1)
            .unwrap_or_default();
    let threads = records::list_threads_for(db, &source_key.0, &source_key.1)?;
    let remotes = list_remote_threads_for(db, source_key)?;
    let reminders: usize = db
        .query_row(
            "SELECT COUNT(*) FROM agent_reminders WHERE projectId = ?1 AND sessionId = ?2 AND status = 'pending'",
            params![source_key.0, source_key.1],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let delayed: usize = db
        .query_row(
            "SELECT COUNT(*) FROM delayed_sends WHERE projectId = ?1 AND sessionId = ?2 AND state = 'armed'",
            params![source_key.0, source_key.1],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let queued: usize = db
        .query_row(
            "SELECT COUNT(*) FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND state = 'queued'",
            params![source_key.0, source_key.1],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let mut thread_rows = Vec::new();
    let mut linked_keys = HashSet::new();
    let now = now_iso();
    for t in &threads {
        linked_keys.insert(t.key());
        let sess = repository.get_session(&t.project_id, &t.session_id)?;
        let lifecycle = sess
            .as_ref()
            .map(effective_lifecycle_state)
            .unwrap_or_else(|| "missing".to_string());
        let state = state::classify_thread_session(
            sess.as_ref(),
            state::ThreadProgress::of(t),
            &now,
            false,
        );
        thread_rows.push(json!({
            "ref": create_global_session_ref(server_id, &t.project_id, &t.session_id),
            "lifecycleState": lifecycle,
            "resolved": t.is_resolved(),
            "closedWithCoordinator": t.closed_with_coordinator_at.is_some(),
            "unreported": t.reported_at.is_none() && !t.is_resolved(),
            "classified": format!("{state:?}"),
        }));
    }
    let orphaned = find_orphaned_started_threads(repository, source_key, &linked_keys)?;
    for (okey, osess) in &orphaned {
        thread_rows.push(json!({
            "ref": create_global_session_ref(server_id, &okey.0, &okey.1),
            "lifecycleState": effective_lifecycle_state(osess),
            "orphanedMarker": true,
        }));
    }
    Ok(json!({
        "isV2Source": is_v2_source,
        "v2StateMoves": is_v2_source,
        "openWorkItems": open_items,
        "finishedWorkLeftBehind": finished_items,
        "automationsReportingToSource": automations_reporting.len(),
        "localThreadsTotal": threads.len(),
        "orphanedStartedThreads": orphaned.len(),
        "remoteThreadsTotal": remotes.len(),
        "pendingScheduledReminders": reminders,
        "armedDelayedSends": delayed,
        "queuedPrompts": queued,
        "threads": thread_rows,
    }))
}
