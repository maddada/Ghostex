use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use gpui::Image;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum GpuiExtensionPermission {
    Exec,
    Cli,
    Ssh,
    Network,
    Clipboard,
    ProjectsRead,
    SessionsRead,
    SpacesRead,
    InboxRead,
    SessionsOpen,
    SessionsManage,
    UsageRead,
    AgentsStart,
}

impl GpuiExtensionPermission {
    pub(crate) fn from_str(value: &str) -> Option<Self> {
        Some(match value {
            "exec" => Self::Exec,
            "cli" => Self::Cli,
            "ssh" => Self::Ssh,
            "network" => Self::Network,
            "clipboard" => Self::Clipboard,
            "projects.read" => Self::ProjectsRead,
            "sessions.read" => Self::SessionsRead,
            "spaces.read" => Self::SpacesRead,
            "inbox.read" => Self::InboxRead,
            "sessions.open" => Self::SessionsOpen,
            "sessions.manage" => Self::SessionsManage,
            "usage.read" => Self::UsageRead,
            "agents.start" => Self::AgentsStart,
            _ => return None,
        })
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Exec => "exec",
            Self::Cli => "cli",
            Self::Ssh => "ssh",
            Self::Network => "network",
            Self::Clipboard => "clipboard",
            Self::ProjectsRead => "projects.read",
            Self::SessionsRead => "sessions.read",
            Self::SpacesRead => "spaces.read",
            Self::InboxRead => "inbox.read",
            Self::SessionsOpen => "sessions.open",
            Self::SessionsManage => "sessions.manage",
            Self::UsageRead => "usage.read",
            Self::AgentsStart => "agents.start",
        }
    }
}

/// CDXC:Extensions 2026-12-09 DECISION: the old `chat-bar` placement is gone from the desktop. User, of its leftover code: "remove the code for it". Chat extensions add actions to the chat box's Extensions pill and slots above the chat box instead (`native_chat/chat_extensions.rs`); gxserver reads an old `chat-bar` manifest as `popup`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GpuiExtensionPlacement {
    View,
    Popup,
    Modal,
}

impl GpuiExtensionPlacement {
    pub(crate) fn from_str(value: &str) -> Option<Self> {
        Some(match value {
            "view" => Self::View,
            "popup" => Self::Popup,
            "modal" => Self::Modal,
            _ => return None,
        })
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Popup => "popup",
            Self::Modal => "modal",
        }
    }
}

/// Where an extension's launcher lives (gxserver `ExtensionScope`, CDXC:Extensions 2026-12-10 in
/// server/src/extensions/types.rs): `Project` ones only in the work area header, `App` ones may
/// also be pinned on the sidebar's rail.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GpuiExtensionScope {
    Project,
    App,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GpuiInstalledExtension {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) icon_image: Arc<Image>,
    pub(crate) declared_permissions: HashSet<GpuiExtensionPermission>,
    pub(crate) granted_permissions: HashSet<GpuiExtensionPermission>,
    pub(crate) placements: Vec<GpuiExtensionPlacement>,
    pub(crate) placement: Option<GpuiExtensionPlacement>,
    pub(crate) popup_size: Option<GpuiExtensionPopupSize>,
    pub(crate) preferences: BTreeMap<String, serde_json::Value>,
    pub(crate) storage: BTreeMap<String, serde_json::Value>,
    pub(crate) runtime_url: Option<String>,
    pub(crate) badge_lines: Vec<String>,
    pub(crate) enabled: bool,
    pub(crate) pinned: bool,
    pub(crate) terminal_pane: bool,
    pub(crate) scope: GpuiExtensionScope,
    /*
    Read from the manifest, never guessed from the runtime URL: a `server.url`
    extension points the surface at a third-party page, which must not receive
    the extension bridge even if that page happens to be served over loopback
    HTTP.
    */
    pub(crate) remote_url_server: bool,
}

impl GpuiInstalledExtension {
    pub(crate) fn bridge_surface_spec(&self) -> Option<crate::cef::ExtensionBridgeSurfaceSpec> {
        if !self.enabled || self.placements.is_empty() {
            return None;
        }
        self.bridge_surface_spec_for_url(self.runtime_url.as_deref()?)
    }

    pub(crate) fn bridge_surface_spec_for_url(
        &self,
        url: &str,
    ) -> Option<crate::cef::ExtensionBridgeSurfaceSpec> {
        if self.remote_url_server {
            let rest = url.strip_prefix("https://")?;
            let authority = rest.get(..rest.find('/').unwrap_or(rest.len()))?;
            return crate::cef::ExtensionBridgeSurfaceSpec::new_remote(
                self.id.clone(),
                format!("https://{authority}"),
            )
            .ok();
        }
        let rest = url.strip_prefix("http://")?;
        let origin_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..origin_end];
        if authority.is_empty() {
            return None;
        }
        let origin = format!("http://{authority}");
        let static_prefix = format!("/ext/{}/", self.id);
        let path_prefix = if rest.get(origin_end..)?.starts_with(&static_prefix) {
            static_prefix
        } else {
            "/".to_string()
        };
        crate::cef::ExtensionBridgeSurfaceSpec::new(self.id.clone(), origin, path_prefix).ok()
    }

    pub(crate) fn launch_placement_label(&self) -> &'static str {
        if self.terminal_pane {
            return "Terminal";
        }
        match self.placement {
            Some(GpuiExtensionPlacement::View) => "View",
            Some(GpuiExtensionPlacement::Popup) => "Popup",
            Some(GpuiExtensionPlacement::Modal) => "Modal",
            None => "Unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GpuiExtensionPopupSize {
    pub(crate) width: f32,
    pub(crate) height: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GpuiExtensionsSnapshot {
    pub(crate) installed: HashMap<String, GpuiInstalledExtension>,
    /// The one-time note after the Community Canvas extension's boards became drawings
    /// (server/src/extensions/canvas_migration.rs), until it is shown.
    pub(crate) canvas_moved: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GpuiExtensionProjectMetadata {
    pub(crate) git_remote_origin_url: Option<String>,
    pub(crate) project_id: String,
    pub(crate) name: String,
    pub(crate) path: Option<String>,
    pub(crate) remote_machine_name: Option<String>,
    pub(crate) is_worktree: bool,
    pub(crate) worktree_branch: Option<String>,
    pub(crate) worktree_name: Option<String>,
    pub(crate) parent_project_id: Option<String>,
    pub(crate) parent_project_name: Option<String>,
}

#[derive(Clone)]
pub(crate) struct GpuiExtensionSurfaceContext {
    pub(crate) placement: GpuiExtensionPlacement,
    pub(crate) start_session: Option<serde_json::Value>,
    /// Its page is a view: Classic's, or one in a pane of Flow.
    pub(crate) is_view: bool,
    /// Its page fills the sidebar (`sidebar_page_context`).
    pub(crate) is_sidebar_page: bool,
}

pub(crate) type GpuiExtensionBridgeResponder = std::rc::Rc<dyn Fn(serde_json::Value)>;
pub(crate) type GpuiExtensionCloseHandler = std::rc::Rc<dyn Fn()>;
