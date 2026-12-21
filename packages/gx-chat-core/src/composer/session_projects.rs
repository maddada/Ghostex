//! Project sections for the phone's + picker.
use crate::transcript::session_mentions::SessionChoice;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProject {
    pub key: String,
    pub label: String,
    pub current: bool,
    pub indices: Vec<usize>,
}

// CDXC:SessionChat 2026-12-21 DECISION: On the phone, default to the chat's project and
// group All projects by project. Keep the original indices for picks and keyboard selection.
pub fn session_projects(matches: &[SessionChoice]) -> Vec<SessionProject> {
    let mut projects = Vec::<SessionProject>::new();
    let mut positions = HashMap::new();
    for (index, choice) in matches.iter().enumerate() {
        // Project IDs are local to a computer. Names alone can identify unrelated folders.
        let key = format!("{}:{}", choice.server_id, choice.project_id);
        let position = *positions.entry(key.clone()).or_insert_with(|| {
            projects.push(SessionProject {
                key,
                label: if choice.project_name.is_empty() {
                    "No project".into()
                } else {
                    choice.project_name.clone()
                },
                current: choice.current_project,
                indices: Vec::new(),
            });
            projects.len() - 1
        });
        projects[position].indices.push(index);
    }
    let mut counts = HashMap::new();
    for group in &projects {
        *counts.entry(group.label.clone()).or_insert(0) += 1;
    }
    for group in &mut projects {
        if counts[&group.label] > 1 {
            let choice = &matches[group.indices[0]];
            let computer = if choice.computer.is_empty() {
                &choice.server_id
            } else {
                &choice.computer
            };
            group.label = format!("{} · {} · {}", group.label, computer, choice.project_id);
        }
    }
    projects.sort_by_key(|group| !group.current);
    projects
}
