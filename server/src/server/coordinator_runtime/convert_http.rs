//! Imports work, and turns an older coordinator into a v2 one.

use super::*;

/// `/api/importCoordinatorWork`: imports a source coordinator's open work (items, active threads,
/// open asks/to-dos, pending/unread Live pages, coming pages, open suggestions, and reminder memory
/// notes) into a v2 coordinator without copying instructions, memory rules, or playbook overrides.
pub(crate) async fn handle_import_coordinator_work_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |error: DomainStateError| {
        domain_error_response(endpoint_path.clone(), request_id.clone(), error)
    };
    let params = body
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let req_str = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (req_str("projectId"), req_str("sessionId")) else {
        return fail(DomainStateError::bad_request(
            "Coordinator import needs destination projectId and sessionId.",
        ));
    };
    let (Some(from_project_id), Some(from_session_id)) =
        (req_str("fromProjectId"), req_str("fromSessionId"))
    else {
        return fail(DomainStateError::bad_request(
            "Coordinator import needs source fromProjectId and fromSessionId.",
        ));
    };
    let is_relayed_owner = matches!(caller, crate::security::Principal::Peer { .. })
        && params
            .get(coordinators::main_import_confirm::RELAYED_IMPORT_OWNER_PARAM)
            .and_then(Value::as_bool)
            == Some(true);
    let is_owner = caller.is_users_own_caller() || is_relayed_owner;
    let is_peer = matches!(caller, crate::security::Principal::Peer { .. });
    let mut options = coordinators::ImportOptions {
        dry_run: params.get("dryRun").and_then(Value::as_bool) == Some(true),
        include_sleeping: params.get("includeSleeping").and_then(Value::as_bool) == Some(true),
        skip_sleeping: params.get("skipSleeping").and_then(Value::as_bool) == Some(true),
        no_page: params.get("noPage").and_then(Value::as_bool) == Some(true),
        no_note: params.get("noNote").and_then(Value::as_bool) == Some(true),
        include_parked: params.get("includeParked").and_then(Value::as_bool) == Some(true),
        carry_notes: params
            .get("carryNotes")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_u64)
                    .filter(|v| *v > 0)
                    .map(|v| v as usize)
                    .collect()
            })
            .unwrap_or_default(),
        carry_notes_ref: params.get("carryNotesRef").and_then(Value::as_bool) == Some(true),
        // Only the phase handler may bind an import to a durable receipt.
        handoff_id: None,
        transfer_pending: caller.is_users_own_caller()
            || is_relayed_owner
                && (params.contains_key("carryNotes")
                    || params.get("carryNotesRef") == Some(&Value::Bool(true))),
        ..coordinators::ImportOptions::default()
    };
    if options.include_sleeping && options.skip_sleeping {
        return fail(DomainStateError::bad_request(
            "Pass either includeSleeping or skipSleeping, not both.",
        ));
    }
    let is_head = matches!(
        caller,
        crate::security::Principal::Session {
            role: crate::security::SessionRole::Head,
            ..
        }
    );
    let caller_session: Option<(String, String)> = match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.clone(), session_id.clone())),
        _ => None,
    };
    if !is_owner && !is_peer && !is_head && caller_session.is_none() {
        return fail(DomainStateError {
            code: "forbidden",
            message:
                "Only you, Ghostex AI, or the receiving coordinator can run coordinator import."
                    .to_string(),
        });
    }
    let run_state = state.clone();
    let run_result = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        if !is_owner && !is_peer && !is_head {
            if let Some((ref cpid, ref csid)) = caller_session {
                if coordinators::read_thread(&db, cpid, csid)?.is_some() {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Worker threads cannot run coordinator import.".to_string(),
                    });
                }
                if coordinators::read_coordinator(&db, cpid, csid)?.is_none() {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "Only a coordinator can run coordinator import.".to_string(),
                    });
                }
                if cpid != &project_id || csid != &session_id {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: "A coordinator can only import work into itself.".to_string(),
                    });
                }
            }
        }
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        let source_key = (from_project_id, from_session_id);
        let dest_key = (project_id, session_id);
        // CDXC:Coordinators 2026-12-29 DECISION (GitHub #1604, row 19):
        // The project's MAIN v2 coordinator may take over another v2 coordinator of the same
        // project with its workers, open items, goal, instructions, memory notes, and standing
        // rules (each attributed with where it came from, unconfirmed rules staying unconfirmed),
        // keeping its own goal and Control panel settings. Main status decides only which
        // coordinator receives those records, never permission: an owner device (or verified
        // owner-relayed peer with RELAYED_MANAGEMENT_HEADER=1) runs immediately; any agent caller
        // or non-owner peer posts a 1-click user confirmation card and moves nothing beforehand.
        let same_project = source_key.0 == dest_key.0;
        let source_is_v2 = coordinators::is_coordinator_v2(&db, &source_key);
        let dest_is_main = coordinators::main_coordinator_of(&db, &repository, &dest_key.0)
            .as_ref()
            == Some(&dest_key);
        let main_v2_merge = same_project && source_is_v2 && dest_is_main;
        if (options.carry_notes_ref || !options.carry_notes.is_empty()) && !is_owner {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Select handoff notes on the owner's device.".into(),
            });
        }
        options.merge_into_main = main_v2_merge;
        if main_v2_merge && !is_owner && !options.dry_run {
            let mut preview_opts = options.clone();
            preview_opts.dry_run = true;
            let (preview, _, _) = coordinators::run_coordinator_import(
                &run_state,
                &db,
                &repository,
                &source_key,
                &dest_key,
                &preview_opts,
            )?;
            let pending = coordinators::main_import_confirm::request_confirmation(
                &run_state,
                &db,
                &repository,
                &source_key,
                &dest_key,
                &options,
                preview,
            )?;
            return Ok((pending, None, Vec::new()));
        }
        coordinators::run_coordinator_import(
            &run_state,
            &db,
            &repository,
            &source_key,
            &dest_key,
            &options,
        )
    })
    .await;

    let (mut result, old_note, moved_remote_threads) = match run_result {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => return fail(error),
        Err(error) => {
            return fail(DomainStateError {
                code: "internalError",
                message: format!("Coordinator import task failed: {error}"),
            });
        }
    };
    if !moved_remote_threads.is_empty() {
        let mut synced_count = 0usize;
        let mut unsynced_refs = Vec::new();
        for moved in moved_remote_threads {
            let thread_ref =
                crate::ids::create_global_session_ref(&moved.key.0, &moved.key.1, &moved.key.2);
            let synced =
                super::coordinator_remote_runtime::sync_moved_remote_thread_peer(moved).await;
            if synced {
                synced_count += 1;
            } else {
                unsynced_refs.push(thread_ref.clone());
            }
            if let Some(threads) = result.get_mut("threads").and_then(Value::as_array_mut) {
                for entry in threads {
                    if entry.get("ref").and_then(Value::as_str) == Some(thread_ref.as_str()) {
                        if let Some(obj) = entry.as_object_mut() {
                            obj.insert("peerSynced".to_string(), json!(synced));
                        }
                    }
                }
            }
        }
        result["remotePeersSynced"] = json!(synced_count);
        result["remotePeersUnsynced"] = json!(unsynced_refs.len());
        if !unsynced_refs.is_empty() {
            let source_ref = result
                .pointer("/from/globalRef")
                .and_then(Value::as_str)
                .unwrap_or("the previous coordinator")
                .to_string();
            let warning = format!(
                "Could not update peer tag on {} moved remote thread(s) ({}); their remote computer still names {source_ref} until reachable and re-linked.",
                unsynced_refs.len(),
                unsynced_refs.join(", "),
            );
            if let Some(warnings) = result.get_mut("warnings").and_then(Value::as_array_mut) {
                warnings.push(Value::String(warning));
            }
        }
    }
    if let Some(note) = old_note {
        let status = coordinators::deliver_old_coordinator_note(state, note).await;
        result["oldCoordinatorNotified"] = json!(status);
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

pub(super) async fn deliver_conversion_followup(
    state: &Arc<AppState>,
    followup: coordinators::ConversionFollowup,
    mut result: Option<&mut Value>,
) {
    if !followup.moved_remote_threads.is_empty() {
        let mut synced_count = 0usize;
        let mut unsynced_refs = Vec::new();
        for moved in followup.moved_remote_threads {
            let thread_ref =
                crate::ids::create_global_session_ref(&moved.key.0, &moved.key.1, &moved.key.2);
            let synced =
                super::coordinator_remote_runtime::sync_moved_remote_thread_peer(moved).await;
            if synced {
                synced_count += 1;
            } else {
                unsynced_refs.push(thread_ref.clone());
            }
            if let Some(res) = result.as_deref_mut() {
                if let Some(threads) = res
                    .pointer_mut("/import/threads")
                    .and_then(Value::as_array_mut)
                {
                    for entry in threads {
                        if entry.get("ref").and_then(Value::as_str) == Some(thread_ref.as_str()) {
                            if let Some(obj) = entry.as_object_mut() {
                                obj.insert("peerSynced".to_string(), json!(synced));
                            }
                        }
                    }
                }
            }
        }
        if let Some(res) = result.as_deref_mut() {
            res["remotePeersSynced"] = json!(synced_count);
            res["remotePeersUnsynced"] = json!(unsynced_refs.len());
            if let Some(imp) = res.get_mut("import").and_then(Value::as_object_mut) {
                imp.insert("remotePeersSynced".to_string(), json!(synced_count));
                imp.insert(
                    "remotePeersUnsynced".to_string(),
                    json!(unsynced_refs.len()),
                );
            }
            if !unsynced_refs.is_empty() {
                let warning = format!(
                    "Could not update peer tag on {} moved remote thread(s) ({}); their remote computer still names {} until reachable and re-linked.",
                    unsynced_refs.len(),
                    unsynced_refs.join(", "),
                    followup.old_global_ref,
                );
                if let Some(warnings) = res
                    .pointer_mut("/import/warnings")
                    .and_then(Value::as_array_mut)
                {
                    warnings.push(Value::String(warning));
                }
            }
        }
    }
    if let Some(note) = followup.old_note {
        let status = coordinators::deliver_old_coordinator_note(state, note).await;
        if let Some(res) = result.as_deref_mut() {
            res["oldCoordinatorNotified"] = json!(status);
            if let Some(imp) = res.get_mut("import").and_then(Value::as_object_mut) {
                imp.insert("oldCoordinatorNotified".to_string(), json!(status));
            }
        }
    }
}

/// `/api/convertCoordinatorToV2`: upgrades a v1 coordinator to v2 (importing open work by default,
/// never copying v1 instructions or playbook), queues when busy unless `now: true`, syncs moved
/// remote thread peers, and delivers the stop-and-forward note to the old v1 backup.
pub(crate) async fn handle_convert_coordinator_to_v2_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |error: DomainStateError| {
        domain_error_response(endpoint_path.clone(), request_id.clone(), error)
    };
    let params = match body.get("params") {
        Some(Value::Object(map)) => map,
        Some(_) => {
            return fail(DomainStateError::bad_request(
                "Converting a coordinator expects a params object.",
            ));
        }
        None => match body.as_object() {
            Some(map) => map,
            None => {
                return fail(DomainStateError::bad_request(
                    "Converting a coordinator needs projectId and sessionId.",
                ));
            }
        },
    };
    let Some(project_id) = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return fail(DomainStateError::bad_request(
            "Converting a coordinator needs projectId and sessionId.",
        ));
    };
    let Some(session_id) = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return fail(DomainStateError::bad_request(
            "Converting a coordinator needs projectId and sessionId.",
        ));
    };
    let cancel = params.get("cancel").and_then(Value::as_bool) == Some(true);
    let import_work = if params.get("noImport").and_then(Value::as_bool) == Some(true) {
        false
    } else {
        params
            .get("importWork")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    };
    let options = coordinators::UpgradeOptions {
        now: params.get("now").and_then(Value::as_bool) == Some(true),
        import_work,
        include_sleeping: params.get("includeSleeping").and_then(Value::as_bool) == Some(true),
        skip_sleeping: params.get("skipSleeping").and_then(Value::as_bool) == Some(true),
        no_page: params.get("noPage").and_then(Value::as_bool) == Some(true),
        no_note: params.get("noNote").and_then(Value::as_bool) == Some(true),
        hold_first_message: params.get("holdFirstMessage").and_then(Value::as_bool) == Some(true),
    };
    if !cancel {
        if let Err(error) = options.validate() {
            return fail(error);
        }
    }
    let caller_session: Option<(String, String)> = match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.clone(), session_id.clone())),
        _ => None,
    };
    let run_state = state.clone();
    let run_result = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        if let Some((ref cpid, ref csid)) = caller_session {
            if coordinators::read_thread(&db, cpid, csid)?.is_some() {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Worker threads cannot convert a coordinator to v2.".to_string(),
                });
            }
        }
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        coordinators::request_v1_to_v2_conversion(
            &run_state,
            &db,
            &repository,
            &(project_id, session_id),
            cancel,
            &options,
        )
    })
    .await;

    let (mut result, followup) = match run_result {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => return fail(error),
        Err(error) => {
            return fail(DomainStateError {
                code: "internalError",
                message: format!("Coordinator upgrade task failed: {error}"),
            });
        }
    };
    if let Some(followup) = followup {
        deliver_conversion_followup(state, followup, Some(&mut result)).await;
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}
