//! What a full-height sidebar page learns from `context()` and `onContextChange`: the open chat,
//! the Space and the project in view, each only when the user allowed that at the install.

use std::collections::HashSet;

use ghostex_gx_core::{MachineId, ProjectKey, SessionKey};
use serde_json::{Value, json};

use super::GpuiExtensionPlacement;
use super::permissions::require_extension_permission;
use super::snapshot::copy_details_from_presentation_session;
use super::types::GpuiExtensionPermission;
use crate::app::core::*;

/// What a page's context is about: the open chat, the Space and the project in view.
pub(super) type SidebarPagePlace = (Option<SessionKey>, Option<String>, Option<ProjectKey>);

/// What `sessions()` says of a chat too.
const OPEN_CHAT_FIELDS: [&str; 7] = [
    "session",
    "sessionId",
    "title",
    "status",
    "activity",
    "agent",
    "lastActive",
];
/// What `projects()` says of a chat's project.
const OPEN_CHAT_PROJECT_FIELDS: [&str; 2] = ["project", "projectPath"];

impl GhostexGpuiApp {
    pub(super) fn sidebar_page_place(&self) -> SidebarPagePlace {
        (
            self.sidebar_page_open_chat(),
            self.sidebar_page_space(),
            self.sidebar_page_project(),
        )
    }

    /// The open chat's row, on this computer: `sessions()` lists no other's.
    fn sidebar_page_open_chat(&self) -> Option<SessionKey> {
        let open = self.gx_store_focused_session()?;
        let open = self.gx_store_main_chat_of(&open).unwrap_or(open);
        open.machine.is_local().then_some(open)
    }

    fn sidebar_page_space(&self) -> Option<String> {
        let spaces = &self.gx_store.sidebar_list.view().spaces;
        let space = spaces.iter().find(|space| space.selected)?;
        Some(space.id.to_string())
    }

    /// The project in view, on this computer: `projects()` lists no other's.
    fn sidebar_page_project(&self) -> Option<ProjectKey> {
        let project = ProjectKey::parse_workspace_project_id(self.view_project_id()?)?;
        project.machine.is_local().then_some(project)
    }

    /// CDXC:Extensions 2026-12-31 WHY:
    /// A sidebar page stands where all chats are listed, so its context says only what the user ticked at the install, and is put together here from nothing: what the general one (`extension_context_payload`, for views and popups) gains later never reaches a page unasked.
    pub(super) fn sidebar_page_context(&self, extension_id: &str) -> Value {
        let extension = self.extensions_snapshot.installed.get(extension_id);
        let allowed = |permission| {
            extension.is_some_and(|extension| {
                require_extension_permission(extension, permission).is_ok()
            })
        };
        let projects = allowed(GpuiExtensionPermission::ProjectsRead);
        let chat = allowed(GpuiExtensionPermission::SessionsRead)
            .then(|| self.sidebar_page_open_chat_details(projects))
            .flatten();
        let space = allowed(GpuiExtensionPermission::SpacesRead)
            .then(|| self.sidebar_page_space())
            .flatten();
        let presentation = self.gx_store.core.presentation();
        let project = projects
            .then(|| self.sidebar_page_project())
            .flatten()
            .and_then(|project| presentation.project(&project));
        json!({
            "activeSession": chat,
            "activeSpaceId": space,
            "startSession": null,
            "project": {
                "name": project.map_or("", |project| project.title.as_str()),
                "path": project.and_then(|project| project.path.as_deref()),
            },
            "worktree": { "isWorktree": false, "branch": null },
            "placement": GpuiExtensionPlacement::View.as_str(),
        })
    }

    fn sidebar_page_open_chat_details(&self, with_project: bool) -> Option<Value> {
        let open = self.sidebar_page_open_chat()?;
        let presentation = self.gx_store.core.presentation();
        let loaded = presentation.loaded_live(&MachineId::Local)?;
        let row = loaded.server_session(&open.project_id, &open.session_id)?;
        let row = serde_json::to_value(row).ok()?;
        let (_, mut details) =
            copy_details_from_presentation_session(&row, &self.extension_projects)?;
        let mut fields = HashSet::from(OPEN_CHAT_FIELDS);
        if with_project {
            fields.extend(OPEN_CHAT_PROJECT_FIELDS);
        }
        details
            .as_object_mut()?
            .retain(|name, _| fields.contains(name.as_str()));
        Some(details)
    }
}
