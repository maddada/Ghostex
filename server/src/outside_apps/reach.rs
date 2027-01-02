//! What an app reaches: the projects the user picked, or all of them, and the chats in those.
//!
//! Ghostex AI's home, Autopilot's project, the place for chats without a project, GBots and
//! everything on connected computers are out of reach whatever the app's list names. What an app
//! doesn't reach is "not found", the same words as for something that doesn't exist.

use serde_json::Value;

use super::store::OutsideApp;
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::{open_gxserver_database, GxserverDatabase};

pub(super) const NO_PROJECT: &str = "No such project. Use an id from list_projects.";
pub(super) const NO_CHAT: &str = "No such chat. Use an id from list_chats.";

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().map(str::trim).unwrap_or_default()
}

/// Whether a project is one of the user's normal ones.
fn is_normal(project: &Value) -> bool {
    !(crate::chief::lists_under_main_hub(project)
        || crate::no_project::is_no_project_project(project)
        || crate::gbots::gbots_project_bot_id(project).is_some())
}

/// The normal projects of this computer, for the window that offers them. Blocking.
pub(super) fn offered(state: &AppState) -> Result<Vec<Value>, String> {
    let failed = "Ghostex couldn't read its projects. Try again.";
    let db = open_gxserver_database(&state.paths).map_err(|_| failed.to_string())?;
    let projects = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .list_projects_without_session_history()
        .map_err(|_| failed.to_string())?;
    let normal = projects.iter().filter(|project| is_normal(project));
    let rows = normal.filter(|project| project["isRecentProject"] != Value::Bool(true));
    Ok(rows
        .map(|row| serde_json::json!({ "id": text(row, "projectId"), "name": name_of(row) }))
        .collect())
}

fn name_of(project: &Value) -> Option<&str> {
    let name = text(project, "name");
    if name.is_empty() {
        text(project, "path").rsplit(['/', '\\']).next()
    } else {
        Some(name)
    }
}

/// The database and what the app reaches in it, read anew for every call.
pub(super) struct Reach<'a> {
    pub(super) db: GxserverDatabase,
    server_id: &'a str,
    /// Project rows the app reaches.
    pub(super) projects: Vec<Value>,
}

impl<'a> Reach<'a> {
    /// Blocking.
    pub(super) fn of(state: &'a AppState, app: &OutsideApp) -> Result<Self, String> {
        let failed = "Ghostex couldn't read its projects. Try again.";
        let db = open_gxserver_database(&state.paths).map_err(|_| failed.to_string())?;
        let server_id = state.metadata.server_id.as_str();
        let mut projects = DomainRepository::new(&db, server_id)
            .list_projects_without_session_history()
            .map_err(|_| failed.to_string())?;
        projects.retain(|project| {
            let id = text(project, "projectId");
            !id.is_empty() && app.projects.allows(id) && is_normal(project)
        });
        Ok(Self {
            db,
            server_id,
            projects,
        })
    }

    pub(super) fn project(&self, id: &str) -> Option<&Value> {
        (self.projects.iter()).find(|project| text(project, "projectId") == id.trim())
    }

    pub(super) fn project_name(&self, id: &str) -> Option<&str> {
        name_of(self.project(id)?)
    }

    /// Whether a chat (its row) is one the app may see: in a project it reaches, not deleted (its
    /// Undo may still run), and neither Ghostex AI nor a GBot, wherever those run.
    pub(super) fn sees(&self, chat: &Value) -> bool {
        let key = (
            text(chat, "projectId").to_string(),
            text(chat, "sessionId").to_string(),
        );
        !key.1.is_empty()
            && self.project(&key.0).is_some()
            && !crate::agents::is_gbot_chat(chat["runtimeSettings"].as_object())
            && !crate::chief::is_ghostex_ai_chat(&self.db, &key)
            && !crate::session_delete::is_deleted_session(chat)
    }

    /// The row of the chat `project:chat`, open or closed.
    pub(super) fn chat(&self, reference: &str) -> Result<Value, String> {
        let not_found = || NO_CHAT.to_string();
        let (project, chat) = reference.trim().split_once(':').ok_or_else(not_found)?;
        self.project(project).ok_or_else(not_found)?;
        DomainRepository::new(&self.db, self.server_id)
            .get_session(project, chat)
            .ok()
            .flatten()
            .filter(|row| self.sees(row))
            .ok_or_else(not_found)
    }
}
