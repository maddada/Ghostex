//! The playbook in effect for a project, and the view the editors show.

use super::*;

/// The project whose copy covers `project_id`: the project itself, or the parent checkout of a
/// worktree project (when that parent still exists).
pub(super) fn playbook_owner(
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> Result<Value, DomainStateError> {
    let project = repository.get_project(project_id)?.ok_or_else(|| {
        DomainStateError::not_found(format!("No project matched \"{project_id}\"."))
    })?;
    let parent_id = project
        .pointer("/worktree/parentProjectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if let Some(parent_id) = parent_id {
        if let Some(parent) = repository.get_project(parent_id)? {
            return Ok(parent);
        }
    }
    Ok(project)
}

pub(super) fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The playbook in effect for an orchestrator in `project_id` (none: outside any project): the
/// project's copy if on, else the all-projects copy if on, else the shipped one.
pub fn resolve_playbook(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: Option<&str>,
) -> Result<(String, PlaybookSource), DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    if let Some(project_id) = project_id.filter(|id| !id.trim().is_empty()) {
        if let Ok(owner) = playbook_owner(repository, project_id) {
            if let Some(own) = playbooks.project(text_of(&owner, "projectId")) {
                if own.enabled {
                    return Ok((own.text, PlaybookSource::Project));
                }
            }
        }
    }
    Ok(playbooks.all_projects_in_effect())
}

/// One scope in the editor's view: its edited copy (if any), the text Reset goes back to, and
/// whether that default changed since the copy was saved.
fn scope_view(copy: Option<&EditedPlaybook>, default: &str) -> Value {
    match copy {
        Some(copy) => json!({
            "edited": true,
            "text": copy.text,
            "enabled": copy.enabled,
            "updatedAt": copy.updated_at,
            "defaultText": default,
            "defaultChanged": !copy.base.is_empty() && copy.base != digest(default),
        }),
        None => json!({
            "edited": false,
            "text": "",
            "enabled": true,
            "defaultText": default,
            "defaultChanged": false,
        }),
    }
}

pub(super) fn playbook_view(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: Option<&str>,
) -> Result<Value, DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    let shipped = shipped_playbook();
    let (all_in_effect, _) = playbooks.all_projects_in_effect();
    let mut view = json!({
        "allProjects": scope_view(playbooks.all.as_ref(), &shipped),
    });
    let mut owner_id_opt: Option<String> = None;
    if let Some(project_id) = project_id {
        let owner = playbook_owner(repository, project_id)?;
        let owner_id = text_of(&owner, "projectId");
        owner_id_opt = Some(owner_id.to_string());
        let mut project = scope_view(playbooks.project(owner_id).as_ref(), &all_in_effect);
        project["projectId"] = json!(owner_id);
        project["name"] = json!(text_of(&owner, "name"));
        project["requestedProjectId"] = json!(project_id);
        project["isWorktree"] = json!(owner_id != project_id);
        view["project"] = project;
    }
    let (base_playbook, source) = resolve_playbook(db, repository, project_id)?;
    let project_map = owner_id_opt
        .as_deref()
        .and_then(|id| playbooks.project_sections(id));
    let (effective_text, _) =
        apply_section_overrides(&base_playbook, &playbooks.section_overrides, project_map);
    let (_, parsed_sections) = parse_playbook_sections(&base_playbook);
    let mut seen_ids = std::collections::HashSet::<String>::new();
    let mut sections_view = Vec::<Value>::new();
    for section in &parsed_sections {
        seen_ids.insert(section.id.clone());
        let global_entry = playbooks
            .section_overrides
            .get(&section.id)
            .and_then(SectionOverride::from_value);
        let project_entry = project_map
            .and_then(|map| map.get(&section.id))
            .and_then(SectionOverride::from_value);
        let global_default_changed = global_entry
            .as_ref()
            .is_some_and(|e| !e.base.is_empty() && e.base != digest(&section.body));
        let project_default_body = global_entry
            .as_ref()
            .map(|e| e.text.as_str())
            .unwrap_or(section.body.as_str());
        let (scope_name, active_text, updated_at, default_changed, overridden) =
            if let Some(ref proj) = project_entry {
                let changed = !proj.base.is_empty() && proj.base != digest(project_default_body);
                (
                    "project",
                    proj.text.as_str(),
                    proj.updated_at.as_str(),
                    changed || global_default_changed,
                    true,
                )
            } else if let Some(ref glob) = global_entry {
                (
                    "allProjects",
                    glob.text.as_str(),
                    glob.updated_at.as_str(),
                    global_default_changed,
                    true,
                )
            } else {
                ("shipped", section.body.as_str(), "", false, false)
            };
        sections_view.push(json!({
            "id": section.id,
            "heading": section.heading,
            "defaultText": section.body,
            "text": active_text,
            "overridden": overridden,
            "scope": scope_name,
            "defaultChanged": default_changed,
            "updatedAt": updated_at,
            "globalOverridden": global_entry.is_some(),
            "globalText": global_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "projectOverridden": project_entry.is_some(),
            "projectText": project_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "orphaned": false,
        }));
    }
    let mut orphan_keys = std::collections::BTreeSet::<String>::new();
    for key in playbooks.section_overrides.keys() {
        if !seen_ids.contains(key) {
            orphan_keys.insert(key.clone());
        }
    }
    if let Some(map) = project_map {
        for key in map.keys() {
            if !seen_ids.contains(key) {
                orphan_keys.insert(key.clone());
            }
        }
    }
    for key in orphan_keys {
        let global_entry = playbooks
            .section_overrides
            .get(&key)
            .and_then(SectionOverride::from_value);
        let project_entry = project_map
            .and_then(|map| map.get(&key))
            .and_then(SectionOverride::from_value);
        let active = project_entry.as_ref().or(global_entry.as_ref());
        let Some(active) = active else { continue };
        let heading = if active.heading.is_empty() {
            key.as_str()
        } else {
            active.heading.as_str()
        };
        sections_view.push(json!({
            "id": key,
            "heading": heading,
            "defaultText": "",
            "text": active.text,
            "overridden": true,
            "scope": if project_entry.is_some() { "project" } else { "allProjects" },
            "defaultChanged": true,
            "updatedAt": active.updated_at,
            "globalOverridden": global_entry.is_some(),
            "globalText": global_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "projectOverridden": project_entry.is_some(),
            "projectText": project_entry.as_ref().map(|e| e.text.as_str()).unwrap_or_default(),
            "orphaned": true,
        }));
    }
    view["source"] = json!(source.as_str());
    view["overrides"] = playbooks
        .overrides
        .clone()
        .unwrap_or_else(|| json!({ "text": "" }));
    view["sections"] = Value::Array(sections_view);
    view["sectionOverrides"] = section_overrides_summary(&playbooks.section_overrides);
    if let Some(map) = project_map {
        view["projectSectionOverrides"] = section_overrides_summary(map);
    } else if owner_id_opt.is_some() {
        view["projectSectionOverrides"] = json!({});
    }
    view["effectiveText"] = json!(effective_text);
    view["oldCopies"] = Value::Array(old_copies(&playbooks, repository));
    let paths = crate::paths::get_gxserver_paths(None);
    // The overrides are the All projects Extra rules (`Playbooks::with_extra_rules`), which
    // `customize_view` appends to this preview itself.
    let ghostex_guide = coordinator_guide_for_version(
        &effective_text,
        "",
        &paths,
        super::v2_rollout::CoordinatorVersion::V2,
    );
    let snap = playbooks.snapshot();
    view["customize"] =
        super::customize::customize_view(db, repository, &paths, project_id, &ghostex_guide, &snap);
    Ok(view)
}
