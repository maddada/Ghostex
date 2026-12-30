//! What a full-height sidebar page learns from `context()` and `onContextChange`: the open chat,
//! the Space and the project in view, each only when the user allowed that at the install.

use std::collections::HashSet;

use ghostex_gx_core::{MachineId, SessionKey};
use serde_json::{Value, json};

use super::GpuiExtensionPlacement;
use super::permissions::require_extension_permission;
use super::snapshot::copy_details_from_presentation_session;
use super::types::GpuiExtensionPermission;
use crate::app::core::*;

/// The open chat and the Space; a page hears of it when they change.
pub(super) type SidebarPagePlace = (Option<SessionKey>, Option<String>);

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
/// What only `projects()` says.
const OPEN_CHAT_PROJECT_FIELDS: [&str; 5] = [
    "project",
    "projectPath",
    "worktree",
    "worktreeBranch",
    "parentProject",
];

impl GhostexGpuiApp {
    pub(super) fn sidebar_page_place(&self) -> SidebarPagePlace {
        let spaces = &self.gx_store.sidebar_list.view().spaces;
        let space = spaces.iter().find(|space| space.selected);
        (
            self.sidebar_page_open_chat(),
            space.map(|space| space.id.to_string()),
        )
    }

    /// The open chat's row, on this computer: `sessions()` lists no other's.
    fn sidebar_page_open_chat(&self) -> Option<SessionKey> {
        let open = self.gx_store_focused_session()?;
        let open = self.gx_store_main_chat_of(&open).unwrap_or(open);
        open.machine.is_local().then_some(open)
    }

    /// CDXC:Extensions 2026-12-31 WHY:
    /// A sidebar page stands where all chats are listed, so its context says only what the user ticked at the install. Views and popups keep the general one (`extension_context_payload`).
    pub(super) fn sidebar_page_context(&self, extension_id: &str) -> Value {
        let extension = self.extensions_snapshot.installed.get(extension_id);
        let allowed = |permission| {
            extension.is_some_and(|extension| {
                require_extension_permission(extension, permission).is_ok()
            })
        };
        let projects = allowed(GpuiExtensionPermission::ProjectsRead);
        let mut context = self.extension_context_payload(
            &self.extension_surface_context(GpuiExtensionPlacement::View),
        );
        context["startSession"] = Value::Null;
        context["activeSession"] = allowed(GpuiExtensionPermission::SessionsRead)
            .then(|| self.sidebar_page_open_chat_details(projects))
            .flatten()
            .unwrap_or_default();
        if !allowed(GpuiExtensionPermission::SpacesRead) {
            context["activeSpaceId"] = Value::Null;
        }
        if !projects {
            context["project"] = json!({ "name": "", "path": null });
            context["worktree"] = json!({ "isWorktree": false, "branch": null });
        }
        context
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
