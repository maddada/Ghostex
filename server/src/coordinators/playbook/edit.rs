//! Saves a change to the playbook.

use super::*;

pub(super) fn param_text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Resolves which scope a section-override write targets (`None` = all projects, `Some(ownerId)` =
/// one project and its worktrees). Keeps `params["projectId"]` usable as caller identity when a
/// coordinator calls `/api/setCoordinatorPlaybook` with `sessionId` to edit a global section.
fn section_target_owner(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    explicit: Option<&Map<String, Value>>,
) -> Result<Option<String>, DomainStateError> {
    let scope = explicit
        .and_then(|map| param_text(map, "scope"))
        .or_else(|| param_text(params, "scope"));
    if scope == Some("allProjects") {
        return Ok(None);
    }
    let target_project = explicit
        .and_then(|map| param_text(map, "projectId"))
        .or_else(|| param_text(params, "targetProjectId"))
        .or_else(|| {
            if scope == Some("project") || param_text(params, "sessionId").is_none() {
                param_text(params, "projectId")
            } else {
                None
            }
        });
    match target_project {
        Some(project_id) => Ok(Some(
            text_of(&playbook_owner(repository, project_id)?, "projectId").to_string(),
        )),
        None => Ok(None),
    }
}

/// Applies `/api/setCoordinatorPlaybook`: `sectionOverride` replaces or resets one `## ` section
/// (global or scoped to one project + its worktrees), `clearSectionOverrides: true` clears all
/// section overrides in that scope, `overrides` saves appended overrides, `reset: true` removes an
/// old full copy, `enabled` turns an existing old copy on or off.
pub(super) fn set_playbook(
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    if let (Some(pid), Some(sid)) = (
        param_text(params, "projectId"),
        param_text(params, "sessionId"),
    ) {
        if super::records::read_thread(db, pid, sid)?.is_some() {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Worker threads cannot change the coordinator playbook.".to_string(),
            });
        }
    }
    let mut playbooks = Playbooks::read(db)?;
    if params.get("clearSectionOverrides").and_then(Value::as_bool) == Some(true) {
        let owner_id = section_target_owner(repository, params, None)?;
        match owner_id {
            Some(owner_id) => {
                playbooks.project_section_overrides.remove(&owner_id);
            }
            None => playbooks.section_overrides.clear(),
        }
        return playbooks.write(db);
    }
    if let Some(section_val) = params.get("sectionOverride") {
        let Some(entry) = section_val.as_object() else {
            return Err(DomainStateError::bad_request(
                "Pass sectionOverride as { section, text?, reset?, scope?, projectId? }.",
            ));
        };
        let Some(raw_section) = param_text(entry, "section") else {
            return Err(DomainStateError::bad_request(
                "Name the playbook section to override (run `ghostex coordinator playbook --sections` to list them).",
            ));
        };
        let owner_id = section_target_owner(repository, params, Some(entry))?;
        let (base_playbook, _) = resolve_playbook(db, repository, owner_id.as_deref())?;
        let (_, sections) = parse_playbook_sections(&base_playbook);
        let scope_existing = match owner_id.as_deref() {
            Some(id) => playbooks.project_sections(id).cloned().unwrap_or_default(),
            None => playbooks.section_overrides.clone(),
        };
        let Some((section_id, heading, shipped_body)) =
            match_section_id(raw_section, &sections, &scope_existing)
        else {
            let valid: Vec<&str> = sections.iter().map(|s| s.id.as_str()).collect();
            return Err(DomainStateError::bad_request(format!(
                "No playbook section matched \"{raw_section}\". Sections: {}.",
                valid.join(", ")
            )));
        };
        let reset = entry.get("reset").and_then(Value::as_bool) == Some(true);
        let next_text = if reset {
            ""
        } else {
            match entry.get("text") {
                Some(Value::String(text)) => text.trim(),
                Some(Value::Null) | None => "",
                Some(_) => {
                    return Err(DomainStateError::bad_request(
                        "Pass sectionOverride.text as text.",
                    ));
                }
            }
        };
        let default_body = match owner_id.as_deref() {
            Some(_) => playbooks
                .section_overrides
                .get(&section_id)
                .and_then(SectionOverride::from_value)
                .map(|g| g.text)
                .unwrap_or_else(|| shipped_body.clone()),
            None => shipped_body.clone(),
        };
        let remove = reset
            || next_text.is_empty()
            || (!default_body.is_empty() && next_text == default_body.trim());
        match owner_id.as_deref() {
            Some(id) => {
                let mut map = playbooks.project_sections(id).cloned().unwrap_or_default();
                if remove {
                    map.remove(&section_id);
                } else {
                    map.insert(
                        section_id,
                        SectionOverride {
                            heading,
                            text: next_text.to_string(),
                            base: digest(&default_body),
                            updated_at: Utc::now().to_rfc3339(),
                        }
                        .to_value(),
                    );
                }
                if map.is_empty() {
                    playbooks.project_section_overrides.remove(id);
                } else {
                    playbooks
                        .project_section_overrides
                        .insert(id.to_string(), Value::Object(map));
                }
            }
            None => {
                if remove {
                    playbooks.section_overrides.remove(&section_id);
                } else {
                    playbooks.section_overrides.insert(
                        section_id,
                        SectionOverride {
                            heading,
                            text: next_text.to_string(),
                            base: digest(&default_body),
                            updated_at: Utc::now().to_rfc3339(),
                        }
                        .to_value(),
                    );
                }
            }
        }
        let total = playbooks.total_override_chars(owner_id.as_deref());
        if total > COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "The playbook overrides are limited to {} characters in total (this would be {}).",
                group_thousands(COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS),
                group_thousands(total),
            )));
        }
        return playbooks.write(db);
    }
    if let Some(overrides) = params.get("overrides") {
        let Some(text) = overrides.as_str() else {
            return Err(DomainStateError::bad_request("Pass the overrides as text."));
        };
        if text.trim().chars().count() > COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "The playbook overrides are limited to {} characters.",
                group_thousands(COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS)
            )));
        }
        // Saved as the All projects Extra rules (`Playbooks::with_extra_rules`, issue #1664).
        playbooks.set_overrides(text);
        return playbooks.write(db);
    }
    let owner_id = match param_text(params, "projectId") {
        Some(project_id) => {
            Some(text_of(&playbook_owner(repository, project_id)?, "projectId").to_string())
        }
        None => None,
    };
    let default = match &owner_id {
        Some(_) => playbooks.all_projects_in_effect().0,
        None => shipped_playbook(),
    };
    let mut copy = match &owner_id {
        Some(owner_id) => playbooks.project(owner_id),
        None => playbooks.all.clone(),
    };
    let reset = params.get("reset").and_then(Value::as_bool) == Some(true);
    let text = params.get("text").and_then(Value::as_str);
    let enabled = params.get("enabled").and_then(Value::as_bool);
    if !reset && text.is_none() && enabled.is_none() {
        return Err(DomainStateError::bad_request(
            "Pass sectionOverride, clearSectionOverrides: true, overrides, retireOldCopies: true, reset: true, or enabled: true or false.",
        ));
    }
    if !reset && text.is_some() {
        return Err(DomainStateError::bad_request(
            "Ghostex's playbook is no longer edited as a full copy, so updates keep arriving: override a section (`ghostex coordinator playbook --set-section <id>`) or add rules (`--set-overrides`) instead.",
        ));
    }
    if reset {
        copy = None;
    } else if let Some(text) = text {
        let text = text.trim();
        if text.chars().count() > COORDINATOR_PLAYBOOK_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "The coordinator playbook is limited to {COORDINATOR_PLAYBOOK_MAX_CHARS} characters."
            )));
        }
        if text.is_empty() {
            return Err(DomainStateError::bad_request(
                "An empty playbook would leave coordinators without their role. Use Reset to Default to go back to the default playbook.",
            ));
        }
        copy = if text == default.trim() {
            None
        } else {
            Some(EditedPlaybook {
                text: text.to_string(),
                enabled: enabled.unwrap_or_else(|| copy.as_ref().is_none_or(|copy| copy.enabled)),
                base: digest(&default),
                updated_at: Utc::now().to_rfc3339(),
            })
        };
    } else if let Some(enabled) = enabled {
        let Some(existing) = copy.as_mut() else {
            return Err(DomainStateError::bad_request(
                "There is no edited playbook to turn on or off here; it already uses the default one.",
            ));
        };
        existing.enabled = enabled;
    }
    match owner_id {
        Some(owner_id) => match copy {
            Some(copy) => {
                playbooks.projects.insert(owner_id, copy.to_value());
            }
            None => {
                playbooks.projects.remove(&owner_id);
            }
        },
        None => playbooks.all = copy,
    }
    playbooks.write(db)
}
