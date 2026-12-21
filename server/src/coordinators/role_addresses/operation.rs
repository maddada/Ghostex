//! Read and mutation policy for role address RPCs.
use super::*;
fn authorize_role_mutation(
    caller: &Principal,
    role_kind: &str,
    allowed_target: Option<&SessionKey>,
) -> Result<(), DomainStateError> {
    if caller.is_users_own_caller() {
        return Ok(());
    }
    match role_kind {
        "chief" => Err(forbidden(
            "Only you at your own device can change the pinned Chief role address.",
        )),
        "gbot" => match caller {
            Principal::Session {
                role: SessionRole::Head,
                ..
            } => Ok(()),
            _ => Err(forbidden(
                "Only you or Ghostex AI (Chief) can register or update a GBot role address.",
            )),
        },
        _ => match caller {
            Principal::Session {
                role: SessionRole::Head,
                ..
            } => Ok(()),
            Principal::Session {
                project_id,
                session_id,
                ..
            } => {
                if allowed_target.is_some_and(|k| k.0 == *project_id && k.1 == *session_id) {
                    Ok(())
                } else {
                    Err(forbidden(
                        "A session can only register or update a role address for itself (or through an acknowledged handoff).",
                    ))
                }
            }
            Principal::Peer { server_id, .. }
                if crate::connected_computers::owner_issued(server_id) =>
            {
                Ok(())
            }
            _ => Err(forbidden(
                "Only you, Ghostex AI (Chief), or the role's own coordinator can change this role address.",
            )),
        },
    }
}

fn caller_label(caller: &Principal) -> String {
    match caller {
        Principal::Owner { device_id } => format!("owner:{device_id}"),
        Principal::Device { device_id } => format!("device:{device_id}"),
        Principal::LocalAgent => "localAgent".to_string(),
        Principal::Session {
            project_id,
            session_id,
            role,
        } => format!("session:{project_id}:{session_id}:{role:?}"),
        Principal::Peer { server_id, .. } => format!("peer:{server_id}"),
        other => other.kind().to_string(),
    }
}

pub(crate) async fn handle_role_addresses_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(p) => p,
        Err(err) => return domain_error_response(endpoint_path, request_id, err),
    };
    let op = params
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("list")
        .trim()
        .to_string();
    let run_state = state.clone();
    let caller_owned = caller.clone();
    let res = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        let server_id = run_state.metadata.server_id.as_str();
        if matches!(op.as_str(), "resolve" | "list") {
            return run_role_addresses_op(&db, &repository, server_id, &caller_owned, &op, &params);
        }
        let tx =
            rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                .map_err(sql_error)?;
        let result =
            run_role_addresses_op(&tx, &repository, server_id, &caller_owned, &op, &params)?;
        tx.commit().map_err(sql_error)?;
        Ok(result)
    })
    .await;

    match res {
        Ok(Ok(value)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Ok(Err(err)) => domain_error_response(endpoint_path, request_id, err),
        Err(err) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("Role address task failed: {err}"),
            },
        ),
    }
}

fn run_role_addresses_op(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    caller: &Principal,
    op: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    match op {
        "list" => {
            let roles = list_role_addresses(
                db,
                text("scope").as_deref(),
                text("scopeId").as_deref(),
                text("roleKind").as_deref(),
            )?;
            let decorated: Vec<Value> = roles
                .into_iter()
                .map(|r| decorate_resolved_role(db, repository, server_id, r))
                .collect();
            Ok(json!({
                "serverId": server_id,
                "roles": decorated,
            }))
        }
        "resolve" => resolve_role_query(db, repository, server_id, params),
        "register" => {
            let scope = text("scope")
                .unwrap_or_else(|| "project".to_string())
                .to_ascii_lowercase();
            if !matches!(scope.as_str(), "project" | "team" | "chief" | "gbot") {
                return Err(DomainStateError::bad_request(
                    "scope must be one of: project, team, chief, gbot.",
                ));
            }
            let role_kind = text("roleKind")
                .unwrap_or_else(|| match scope.as_str() {
                    "chief" => "chief".to_string(),
                    "gbot" => "gbot".to_string(),
                    _ => "coordinator".to_string(),
                })
                .to_ascii_lowercase();
            if !matches!(role_kind.as_str(), "coordinator" | "chief" | "gbot") {
                return Err(DomainStateError::bad_request(
                    "roleKind must be one of: coordinator, chief, gbot.",
                ));
            }
            let (target_server_id, target_project_id, target_session_id) =
                resolve_target_triple(server_id, params)?;
            let target_key = (target_project_id.clone(), target_session_id.clone());
            authorize_role_mutation(caller, &role_kind, Some(&target_key))?;

            if target_server_id != server_id {
                return Err(forbidden(
                    "Register the role on its own computer with --computer.",
                ));
            }
            if matches!(scope.as_str(), "chief" | "gbot") && scope != role_kind
                || matches!(role_kind.as_str(), "chief" | "gbot") && scope != role_kind
            {
                return Err(forbidden("Choose the matching role scope."));
            }
            if target_server_id == server_id {
                verify_local_target_ready(db, repository, &target_key, &role_kind)?;
            }

            let scope_id = match scope.as_str() {
                "chief" => "chief".to_string(),
                "project" => text("scopeId").unwrap_or_else(|| target_project_id.clone()),
                "team" => text("scopeId").unwrap_or_else(|| "default".to_string()),
                "gbot" => text("scopeId").ok_or_else(|| {
                    DomainStateError::bad_request("GBot role addresses require scopeId (botId).")
                })?,
                _ => unreachable!(),
            };
            if role_kind == "gbot" {
                let target = repository
                    .get_session(&target_key.0, &target_key.1)?
                    .ok_or_else(|| forbidden("GBot chat unavailable."))?;
                if !crate::gbots::chat_of(&target).is_some_and(|chat| chat.0 == scope_id) {
                    return Err(forbidden("Use the bot ID for this GBot chat."));
                }
            }
            if (scope == "project" && scope_id != target_key.0)
                || (scope == "team"
                    && matches!(
                        caller,
                        Principal::Session {
                            role: SessionRole::Coordinator,
                            ..
                        }
                    ))
            {
                return Err(forbidden(
                    "Use the coordinator's project or ask the owner to register a team role.",
                ));
            }
            let display_name = text("displayName")
                .or_else(|| text("name"))
                .or_else(|| text("slug"))
                .ok_or_else(|| {
                    DomainStateError::bad_request("Pass `displayName` or `slug` for the role.")
                })?;
            let slug = slugify_role(text("slug").as_deref().unwrap_or(&display_name));
            if slug.is_empty() {
                return Err(DomainStateError::bad_request(
                    "Role slug must contain at least one letter or digit.",
                ));
            }

            let max_compactions = params
                .get("maxCompactions")
                .and_then(Value::as_u64)
                .filter(|v| *v > 0 && *v <= 100)
                .map(|v| v as u32);
            let quiet_handoff = params
                .get("quietHandoff")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let now = now_iso();
            let target_global_ref = create_global_session_ref(
                &target_server_id,
                &target_project_id,
                &target_session_id,
            );

            let mut record = if let Some(mut existing) =
                read_role_by_scope_slug(db, &scope, &scope_id, &slug)?
            {
                if existing.target_global_ref != target_global_ref
                    || existing.role_kind != role_kind
                {
                    return Err(forbidden(
                        "This address is already assigned. Complete the handoff before changing its owner.",
                    ));
                }
                existing.display_name = display_name;
                existing.role_kind = role_kind;
                if max_compactions.is_some() {
                    existing.policy.max_compactions = max_compactions;
                }
                if params.contains_key("quietHandoff") {
                    existing.policy.quiet_handoff = quiet_handoff;
                }
                existing.updated_at = now;
                existing
            } else {
                RoleAddressRecord {
                    role_id: format!("role_{}", &Uuid::new_v4().simple().to_string()[..12]),
                    scope,
                    scope_id,
                    slug,
                    display_name,
                    role_kind,
                    target_server_id,
                    target_project_id,
                    target_session_id,
                    target_global_ref,
                    previous_targets: Vec::new(),
                    policy: RolePolicy {
                        max_compactions,
                        quiet_handoff,
                    },
                    version: 1,
                    created_by: Some(caller_label(caller)),
                    created_at: now.clone(),
                    updated_at: now,
                }
            };
            write_role_record(db, &record)?;
            if record.target_server_id == server_id && record.policy.max_compactions.is_some() {
                let _ = super::super::compaction_policy::set_compaction_policy(
                    db,
                    &(
                        record.target_project_id.clone(),
                        record.target_session_id.clone(),
                    ),
                    record.policy.max_compactions,
                );
            }
            record = read_role_by_id(db, &record.role_id)?.unwrap_or(record);
            Ok(json!({
                "role": decorate_resolved_role(db, repository, server_id, record),
            }))
        }
        "point" => {
            let role = find_role_from_params(db, params)?;
            let old_key = (
                role.target_project_id.clone(),
                role.target_session_id.clone(),
            );
            authorize_role_mutation(caller, &role.role_kind, Some(&old_key))?;
            let (new_server_id, new_project_id, new_session_id) =
                resolve_target_triple(server_id, params)?;
            let new_key = (new_project_id.clone(), new_session_id.clone());
            if new_server_id != server_id {
                return Err(forbidden(
                    "A role must be verified on the computer that hosts it.",
                ));
            }
            verify_local_target_ready(db, repository, &new_key, &role.role_kind)?;
            let handoff_id = text("handoffId");
            if old_key != new_key && role.role_kind != "gbot" {
                return Err(forbidden(
                    "Commit the verified handoff to change this role's destination.",
                ));
            }
            if role.role_kind == "gbot" {
                let target = repository
                    .get_session(&new_key.0, &new_key.1)?
                    .ok_or_else(|| forbidden("GBot chat unavailable."))?;
                if !crate::gbots::chat_of(&target).is_some_and(|chat| chat.0 == role.scope_id) {
                    return Err(forbidden("Choose a chat of this GBot."));
                }
            }
            let now = now_iso();
            let new_ref =
                create_global_session_ref(&new_server_id, &new_project_id, &new_session_id);
            let mut updated = role;
            if updated.target_global_ref != new_ref {
                carry_send_receipts(db, &old_key, &new_key)?;
                let prev = PreviousRoleTarget {
                    server_id: updated.target_server_id.clone(),
                    project_id: updated.target_project_id.clone(),
                    session_id: updated.target_session_id.clone(),
                    global_ref: updated.target_global_ref.clone(),
                    retired_at: now.clone(),
                    handoff_id,
                };
                if !updated
                    .previous_targets
                    .iter()
                    .any(|p| p.global_ref == prev.global_ref)
                {
                    updated.previous_targets.push(prev);
                }
                updated.target_server_id = new_server_id;
                updated.target_project_id = new_project_id;
                updated.target_session_id = new_session_id;
                updated.target_global_ref = new_ref;
                updated.version += 1;
                updated.updated_at = now;
                write_role_record(db, &updated)?;
            }
            Ok(json!({
                "role": decorate_resolved_role(db, repository, server_id, updated),
            }))
        }
        "policy" => {
            let role = find_role_from_params(db, params)?;
            let target_key = (
                role.target_project_id.clone(),
                role.target_session_id.clone(),
            );
            authorize_role_mutation(caller, &role.role_kind, Some(&target_key))?;
            let mut updated = role;
            if params.contains_key("maxCompactions") {
                updated.policy.max_compactions = params
                    .get("maxCompactions")
                    .and_then(Value::as_u64)
                    .filter(|v| *v > 0 && *v <= 100)
                    .map(|v| v as u32);
            }
            if let Some(quiet) = params.get("quietHandoff").and_then(Value::as_bool) {
                updated.policy.quiet_handoff = quiet;
            }
            updated.version += 1;
            updated.updated_at = now_iso();
            write_role_record(db, &updated)?;
            if updated.target_server_id == server_id {
                let _ = super::super::compaction_policy::set_compaction_policy(
                    db,
                    &target_key,
                    updated.policy.max_compactions,
                );
            }
            Ok(json!({
                "role": decorate_resolved_role(db, repository, server_id, updated),
            }))
        }
        "remove" => {
            let role = find_role_from_params(db, params)?;
            let target_key = (
                role.target_project_id.clone(),
                role.target_session_id.clone(),
            );
            authorize_role_mutation(caller, &role.role_kind, Some(&target_key))?;
            db.execute(
                "DELETE FROM role_addresses WHERE roleId = ?1",
                params![role.role_id],
            )
            .map_err(sql_error)?;
            Ok(json!({
                "removed": true,
                "roleId": role.role_id,
                "address": role.canonical_address(),
            }))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown roleAddresses op `{other}`. Use list, resolve, register, point, policy, or remove."
        ))),
    }
}

fn find_role_from_params(
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<RoleAddressRecord, DomainStateError> {
    if let Some(role_id) = params
        .get("roleId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return read_role_by_id(db, role_id)?
            .ok_or_else(|| DomainStateError::not_found(format!("No role address {role_id}.")));
    }
    if let Some(address) = params
        .get("address")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let stripped = address
            .strip_prefix("role:")
            .or_else(|| address.strip_prefix("ROLE:"))
            .unwrap_or(address);
        let parts: Vec<&str> = stripped.split(':').collect();
        if parts.len() == 3 {
            if let Some(rec) = read_role_by_scope_slug(
                db,
                &parts[0].to_ascii_lowercase(),
                parts[1],
                &slugify_role(parts[2]),
            )? {
                return Ok(rec);
            }
        }
        let slug = slugify_role(stripped);
        let matches: Vec<RoleAddressRecord> = list_role_addresses(db, None, None, None)?
            .into_iter()
            .filter(|r| r.slug == slug || r.canonical_address().eq_ignore_ascii_case(address))
            .collect();
        if matches.len() == 1 {
            return Ok(matches.into_iter().next().expect("one"));
        }
    }
    Err(DomainStateError::not_found(
        "Specify `roleId` or an unambiguous `address` (such as `role:project:<projectId>:<slug>`).",
    ))
}
