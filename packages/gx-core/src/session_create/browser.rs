//! The two browser opens the sidebar asks for: a project header's New Browser Tab
//! (`openBrowserPaneInGroup`) and the Quick Browser Tab (`openBrowserChat`).
//!
//! CDXC:Browser 2026-09-25 WHY:
//! Both used to leave Rust for the app runtime, which resolved the group and posted
//! `postOpenBrowserUrl` or the remote ports action straight back to Rust. The resolution is this
//! file; the host performs the open with the same payload the runtime posted, so the reviewed
//! browser door (`open_browser_url_from_renderer_command`) and the remote ports page stay the only
//! places a tab is made.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/create/browser.rs.

use serde_json::{json, Value};

use crate::keys::ProjectKey;
use crate::presentation_store::PresentationStore;
use crate::sidebar_actions::{
    NATIVE_PROJECT_PATH_ACTION_MESSAGE_TYPE, NATIVE_PROJECT_PATH_ACTION_MESSAGE_VERSION,
};

use super::target::group_project;

/// The page a new browser page opens where its project has no repository page.
pub const DEFAULT_BROWSER_LAUNCH_URL: &str = "https://www.google.com";

/// The address of a browser open that names no page: a new page, which opens on
/// [`new_browser_page_url`]. Empty, so that a link to Google itself is never taken for one.
pub const NEW_BROWSER_PAGE: &str = "";

/// Where a new browser page of `project` opens; `None` is a page of no project.
///
/// CDXC:Browser 2026-12-27 DECISION:
/// User: "yes browser should open the project's github by default but if no project then opens google". Only a page opened without an address: saved pages, links and an address typed or named by an agent open as they are. A repository somewhere else (GitLab and the like) opens its own page, as the Browser's Home button does.
pub fn new_browser_page_url(
    presentation: &PresentationStore,
    project: Option<&ProjectKey>,
) -> String {
    project
        .and_then(|project| presentation.project(project))
        .and_then(|project| project.git_remote_origin_url.value())
        .and_then(|remote| repository_web_url(remote))
        .unwrap_or_else(|| DEFAULT_BROWSER_LAUNCH_URL.to_string())
}

/// The web page of the repository a git remote names, without the sign-in details a remote may
/// carry. `None` for a remote that has no page (a folder, another protocol).
pub fn repository_web_url(remote: &str) -> Option<String> {
    let remote = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let (scheme, host, repository) = if let Some(path) = remote.strip_prefix("git@") {
        let (host, repository) = path.split_once(':')?;
        ("https", host, repository)
    } else if let Some(path) = remote.strip_prefix("ssh://git@") {
        let (host, repository) = path.split_once('/')?;
        ("https", host, repository)
    } else {
        let (scheme, path) = remote.split_once("://")?;
        if !matches!(scheme, "http" | "https") {
            return None;
        }
        let (authority, repository) = path.split_once('/')?;
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        (scheme, host, repository)
    };
    // A second GitHub account is usually an ssh host alias (`github.com-work`), which has no page.
    let host = if host.starts_with("github.com-") {
        "github.com"
    } else {
        host
    };
    let repository = repository.trim_start_matches('/');
    (!host.is_empty() && !repository.is_empty()).then(|| format!("{scheme}://{host}/{repository}"))
}

/// What a project header's New Browser Tab does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserPaneOpen {
    /// A project on this computer: make its group the active one, then open the launch URL in
    /// that project's browser tabs with no reuse.
    ///
    /// CDXC:Browser 2026-07-12:
    /// Browser tabs are project-keyed local CEF panes, so remote projects reuse the same workarea
    /// through their machine-scoped project ids. The open carries the explicit target project id
    /// so the host swaps the browser project model before creating the tab instead of racing the
    /// async active-project context round-trip.
    Local {
        project_id: String,
        group_id: String,
    },
    /// A project on a remote machine: make its group the active one, then open the machine's
    /// listening-ports page.
    ///
    /// CDXC:RemoteMachines 2026-07-30:
    /// A remote project's Browser pane defaults to the machine's listening-ports page instead of
    /// the generic launch URL, so the tab lands on the remote's address with its running apps one
    /// click away. Rust owns SSH port discovery, page generation, and the final tab URL; the
    /// request carries only the fixed action plus the machine-scoped project id.
    Remote {
        project: ProjectKey,
        group_id: String,
    },
}

impl BrowserPaneOpen {
    /// The `postNativeProjectPathAction` payload the remote branch posted, built the same way:
    /// the machine-scoped project id and the fixed action name, nothing else.
    pub fn remote_native_payload(&self) -> Option<Value> {
        match self {
            Self::Local { .. } => None,
            Self::Remote { project, .. } => Some(json!({
                "action": "openRemoteProjectPortsBrowser",
                "projectId": project.to_workspace_project_id(),
                "type": NATIVE_PROJECT_PATH_ACTION_MESSAGE_TYPE,
                "version": NATIVE_PROJECT_PATH_ACTION_MESSAGE_VERSION,
            })),
        }
    }

    /// The group the open makes active.
    pub fn group_id(&self) -> &str {
        match self {
            Self::Local { group_id, .. } | Self::Remote { group_id, .. } => group_id,
        }
    }
}

/// `openBrowserPaneInGroup(groupId = this.activeGroupId)`. `None` is the TypeScript's early return:
/// no group, or a group that names no project.
pub fn plan_browser_pane_open(group_id: Option<&str>) -> Option<BrowserPaneOpen> {
    let group_id = group_id.filter(|group_id| !group_id.is_empty())?;
    let project = group_project(group_id)?;
    Some(match project.machine.is_local() {
        true => BrowserPaneOpen::Local {
            project_id: project.project_id,
            group_id: group_id.to_string(),
        },
        false => BrowserPaneOpen::Remote {
            project,
            group_id: group_id.to_string(),
        },
    })
}
