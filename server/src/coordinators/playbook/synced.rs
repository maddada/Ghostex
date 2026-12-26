//! The same overrides through settings sync.

use super::*;

/// The edited copies as settings sync carries them, `{text, enabled}`: the all-projects one and
/// each project's, by project id.
pub fn synced_playbooks(
    db: &Connection,
) -> Result<(Option<Value>, Vec<(String, Value)>), DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    let carried = |copy: &EditedPlaybook| json!({ "text": copy.text, "enabled": copy.enabled });
    let projects = playbooks
        .projects
        .keys()
        .filter_map(|project_id| {
            Some((project_id.clone(), carried(&playbooks.project(project_id)?)))
        })
        .collect();
    Ok((playbooks.all.as_ref().map(carried), projects))
}

/// Writes copies settings sync brought from another computer: `all` when it changed (`Some(None)`
/// removes it) and each changed project's (`None` removes it). Each is based on the playbook it
/// replaces here, as an edit made here would be.
pub fn write_synced_playbooks(
    db: &Connection,
    all: Option<Option<&Value>>,
    projects: &[(String, Option<&Value>)],
) -> Result<(), DomainStateError> {
    let mut playbooks = Playbooks::read(db)?;
    let copy = |value: &Value, base: String| {
        Some(EditedPlaybook {
            text: value.get("text")?.as_str()?.to_string(),
            enabled: value.get("enabled").and_then(Value::as_bool) != Some(false),
            base,
            updated_at: now_iso(),
        })
    };
    if let Some(all) = all {
        playbooks.all = all.and_then(|value| copy(value, digest(&shipped_playbook())));
    }
    for (project_id, value) in projects {
        let base = digest(&playbooks.all_projects_in_effect().0);
        match value.and_then(|value| copy(value, base)) {
            Some(copy) => {
                playbooks
                    .projects
                    .insert(project_id.clone(), copy.to_value());
            }
            None => {
                playbooks.projects.remove(project_id);
            }
        }
    }
    playbooks.write(db)
}

/// The user's overrides as settings sync carries them, `{text, sectionOverrides?}`, when there are
/// any. `sectionOverrides` is omitted when empty so older computers see the exact `{text}` shape.
pub fn synced_playbook_overrides(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    let playbooks = Playbooks::read(db)?;
    let text = playbooks.overrides_text();
    let mut synced_sections = Map::new();
    for (key, value) in &playbooks.section_overrides {
        if let Some(entry) = SectionOverride::from_value(value) {
            synced_sections.insert(
                key.clone(),
                json!({ "heading": entry.heading, "text": entry.text }),
            );
        }
    }
    if text.is_empty() && synced_sections.is_empty() {
        return Ok(None);
    }
    let mut out = json!({ "text": text });
    if !synced_sections.is_empty() {
        out["sectionOverrides"] = Value::Object(synced_sections);
    }
    Ok(Some(out))
}

/// Writes overrides settings sync brought from another computer (`None` removes both appended and
/// global section overrides; a payload without `sectionOverrides` from an older computer updates
/// only `text` so newer section overrides are preserved).
pub fn write_synced_playbook_overrides(
    db: &Connection,
    value: Option<&Value>,
) -> Result<(), DomainStateError> {
    let mut playbooks = Playbooks::read(db)?;
    let mut changed = false;
    match value {
        None => {
            if !playbooks.overrides_text().is_empty() || !playbooks.section_overrides.is_empty() {
                playbooks.set_overrides("");
                playbooks.section_overrides.clear();
                changed = true;
            }
        }
        Some(value) => {
            let text = text_of(value, "text");
            if playbooks.overrides_text() != text.trim() {
                playbooks.set_overrides(text);
                changed = true;
            }
            if let Some(incoming) = value.get("sectionOverrides").and_then(Value::as_object) {
                let (_, shipped_sections) = parse_playbook_sections(&shipped_playbook());
                let mut next = Map::new();
                for (key, item) in incoming {
                    let body = item
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default();
                    if body.is_empty() {
                        continue;
                    }
                    let shipped_match = shipped_sections.iter().find(|s| s.id == *key);
                    let heading = item
                        .get("heading")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|h| !h.is_empty())
                        .map(str::to_string)
                        .or_else(|| shipped_match.map(|s| s.heading.clone()))
                        .unwrap_or_else(|| key.clone());
                    let base = shipped_match.map(|s| digest(&s.body)).unwrap_or_default();
                    next.insert(
                        key.clone(),
                        SectionOverride {
                            heading,
                            text: body.to_string(),
                            base,
                            updated_at: now_iso(),
                        }
                        .to_value(),
                    );
                }
                let same_keys = next.len() == playbooks.section_overrides.len()
                    && next.iter().all(|(k, v)| {
                        playbooks
                            .section_overrides
                            .get(k)
                            .and_then(|old| old.get("text"))
                            == v.get("text")
                    });
                if !same_keys {
                    playbooks.section_overrides = next;
                    changed = true;
                }
            }
        }
    }
    if !changed {
        return Ok(());
    }
    playbooks.write(db)
}

/// The user's playbook overrides (empty when there are none).
pub fn playbook_overrides(db: &Connection) -> Result<String, DomainStateError> {
    Ok(Playbooks::read(db)?.overrides_text())
}

/// The playbook Ghostex ships (role.rs `COORDINATOR_PLAYBOOK_MD`).
pub fn shipped_playbook() -> String {
    coordinator_playbook().trim().to_string()
}
