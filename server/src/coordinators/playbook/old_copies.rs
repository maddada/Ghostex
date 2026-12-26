//! Moves an edited full copy to a file and back to Ghostex's playbook.

use super::*;

/// The full copies saved before overrides (see the module note): `{ scope: "allProjects" |
/// "project", projectId?, name?, enabled }`, the all-projects one first.
pub(super) fn old_copies(playbooks: &Playbooks, repository: &DomainRepository<'_>) -> Vec<Value> {
    let mut copies = Vec::new();
    if let Some(all) = &playbooks.all {
        copies.push(json!({ "scope": "allProjects", "enabled": all.enabled }));
    }
    for project_id in playbooks.projects.keys() {
        let Some(copy) = playbooks.project(project_id) else {
            continue;
        };
        let name = repository
            .get_project(project_id)
            .ok()
            .flatten()
            .map(|project| text_of(&project, "name").to_string())
            .unwrap_or_default();
        copies.push(json!({
            "scope": "project",
            "projectId": project_id,
            "name": name,
            "enabled": copy.enabled,
        }));
    }
    copies
}

/// A file name made of `name`'s letters and digits, for an old copy's Markdown file.
fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let stem = stem
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if stem.is_empty() {
        "project".to_string()
    } else {
        stem
    }
}

/// Saves every full copy as a Markdown file in `dir` and removes them all, so every coordinator
/// follows Ghostex's playbook (and the overrides). Returns the files written.
pub(super) fn retire_old_copies(
    db: &Connection,
    repository: &DomainRepository<'_>,
    dir: &std::path::Path,
) -> Result<Vec<String>, DomainStateError> {
    let mut playbooks = Playbooks::read(db)?;
    let mut copies: Vec<(String, String)> = Vec::new();
    if let Some(all) = &playbooks.all {
        copies.push(("all-projects".to_string(), all.text.clone()));
    }
    for project_id in playbooks.projects.keys() {
        if let Some(copy) = playbooks.project(project_id) {
            let name = repository
                .get_project(project_id)
                .ok()
                .flatten()
                .map(|project| text_of(&project, "name").to_string())
                .unwrap_or_else(|| project_id.clone());
            copies.push((format!("project-{}", file_stem(&name)), copy.text));
        }
    }
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    std::fs::create_dir_all(dir).map_err(|error| {
        DomainStateError::bad_request(format!(
            "Could not make {} for the old playbooks: {error}",
            dir.display()
        ))
    })?;
    let date = Utc::now().format("%Y-%m-%d").to_string();
    let mut saved = Vec::new();
    for (stem, text) in copies {
        let mut path = dir.join(format!("{stem}-{date}.md"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{stem}-{date}-{n}.md"));
            n += 1;
        }
        std::fs::write(&path, format!("{}\n", text.trim())).map_err(|error| {
            DomainStateError::bad_request(format!(
                "Could not save the old playbook to {}: {error}",
                path.display()
            ))
        })?;
        saved.push(path.display().to_string());
    }
    playbooks.all = None;
    playbooks.projects.clear();
    playbooks.write(db)?;
    Ok(saved)
}
