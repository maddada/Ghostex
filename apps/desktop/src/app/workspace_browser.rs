//! Which Browser profile a workspace's tabs use, and the wait for its disk-backed context.
use crate::app::core::*;
use crate::app::gx_store::ComputerMark;
use crate::app::model::browser_profiles::*;
use crate::app::model::browser_tabs::types::*;
use crate::app::model::titlebar_mode::*;
use crate::app::window::native_modal_kit::ComputerGlyph;
use crate::app::window::native_modal_kit::lettered_mark::*;
use crate::app::window::space_editor_modal::*;
use crate::cef;
use crate::cef::WorkspaceBrowserContextState;
use crate::prelude::*;
use crate::support_logs;
use crate::support_logs::*;
use futures::FutureExt as _;

const WORKSPACE_BROWSER_CONTEXT_WAIT: Duration = Duration::from_secs(10);

thread_local! {
    static WORKSPACE_BROWSER_CONTEXT_WAITS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// CDXC:Browser 2026-10-09 DECISION:
/// User: each workspace has its own browser sign-ins (cookies), so a user can be signed in to github.com or linear.app as their work account in the Work workspace and as themselves in Personal. A workspace's Browser profile id is `workspace-<workspaceId>`; the default (Personal) workspace, passed as `None`, keeps today's Default profile so existing sign-ins stay where they are. Ids that are not already lowercase letters, digits and dashes (or too long for a cache folder name) are hashed so two workspaces never share a folder.
pub(crate) fn workspace_browser_profile(workspace_id: Option<&str>) -> String {
    let Some(workspace_id) = workspace_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return BrowserProfileId::default_profile().cef_profile_string();
    };
    let profile = format!("workspace-{workspace_id}");
    if cef::cef_profile_cache_segment(&profile).is_some() {
        return profile;
    }
    use sha2::{Digest, Sha256};
    let digest = hex::encode(Sha256::digest(workspace_id.as_bytes()));
    format!("workspace-h{}", &digest[..32])
}

/// CDXC:Browser 2026-10-09 WHY:
/// Only the Default Browser profile follows the workspace. Generated "Profile N" ids are app-global and memory-backed, and stay that way: they are reused across windows and workspaces, so making them disk-backed would carry one workspace's sign-ins into another's "Profile 2".
pub(crate) fn browser_cef_profile_for_workspace(
    profile_id: BrowserProfileId,
    workspace_id: Option<&str>,
) -> String {
    if profile_id == BrowserProfileId::default_profile() {
        workspace_browser_profile(workspace_id)
    } else {
        profile_id.cef_profile_string()
    }
}

/// The drawing of a workspace icon id (gx-protocol `WORKSPACE_ICONS`).
fn workspace_icon_asset(icon_id: &str) -> &'static str {
    match icon_id {
        "home" => "titlebar/home.svg",
        "briefcase" => "titlebar/briefcase.svg",
        "building" => "titlebar/building.svg",
        "users" => "titlebar/users.svg",
        "coffee" => "titlebar/coffee.svg",
        "camera" => "titlebar/camera.svg",
        "music" => "titlebar/music.svg",
        "palette" => "titlebar/palette.svg",
        "plane" => "titlebar/plane.svg",
        "leaf" => "titlebar/leaf.svg",
        "moon" => "titlebar/moon.svg",
        _ => "titlebar/user.svg",
    }
}

/// The words for whose sign-ins a tab uses: the Profile button's tooltip and its menu's first row.
pub(crate) fn browser_sign_ins_label(mark: &ComputerMark) -> String {
    format!("Sign-ins: {}", mark.name)
}

/// Signs a workspace's Browser profile out of everything (see `cef::clear_workspace_browser_profile`).
/// The Workspaces settings page's "Sign out of all sites" (`clearWorkspaceBrowserSignins`).
pub(crate) fn clear_workspace_browser_signins(workspace_id: &str) -> Result<(), String> {
    let profile = workspace_browser_profile(Some(workspace_id));
    if !cef::cef_profile_is_workspace(&profile) {
        return Err("The default workspace uses the Default Browser profile".into());
    }
    cef::clear_workspace_browser_profile(&profile).map_err(|error| error.to_string())
}

/// Starts a workspace profile's context with no page on it, for work that needs only the context
/// (Settings' Forget all answers), and resolves true once it is ready. False for other profiles,
/// when it fails or takes too long, and when the CEF runtime is not running: that stays deferred
/// until a web view needs it (CDXC:CefRuntime 2026-09-19).
pub(crate) fn start_workspace_browser_context(
    profile: &str,
    cx: &App,
) -> impl std::future::Future<Output = bool> + 'static {
    let state = (cef::cef_profile_is_workspace(profile) && cef::context_initialized())
        .then(|| cef::prepare_workspace_browser_context(profile).ok())
        .flatten();
    let timer = cx
        .background_executor()
        .timer(WORKSPACE_BROWSER_CONTEXT_WAIT);
    async move {
        let receiver = match state {
            Some(WorkspaceBrowserContextState::Ready) => return true,
            Some(WorkspaceBrowserContextState::Pending(receiver)) => receiver,
            _ => return false,
        };
        let timer = timer.fuse();
        let mut receiver = receiver.fuse();
        futures::pin_mut!(timer);
        futures::select! {
            result = receiver => result.unwrap_or(false),
            _ = timer => false,
        }
    }
}

impl GhostexGpuiApp {
    /// The CEF profile a Browser tab or website view opens with in this window.
    pub(crate) fn browser_tab_cef_profile(&self, profile_id: BrowserProfileId) -> String {
        // The window's workspace (`None` = the default workspace, gx_store/workspaces.rs).
        let workspace_id = self.gx_store_window_non_default_workspace_id();
        browser_cef_profile_for_workspace(profile_id, workspace_id.as_deref())
    }

    /// The CEF profile the open project's Browser tabs and website views use: the window's
    /// (`browser_tab_cef_profile`), except for another workspace's project this window lists
    /// through that workspace's Spaces, whose pages sign in with that workspace's own profile, as
    /// they would in its own window.
    ///
    /// CDXC:Workspaces 2026-11-26 DECISION:
    /// User: a Work project opened from Work's Spaces shown in Personal keeps Work's accounts, so
    /// its Browser sign-ins are Work's, not Personal's (the parked tabs already follow their
    /// project's workspace, browser_parked_runtime.rs).
    ///
    /// A Space with a choice of its own (Ghostex Flow, gx_store/flow_sign_ins.rs) comes first.
    pub(crate) fn browser_project_tab_cef_profile(&self, profile_id: BrowserProfileId) -> String {
        let project = self.browser_tabs_project_id.as_deref();
        project
            .filter(|_| profile_id == BrowserProfileId::default_profile())
            .and_then(|project| self.space_page_profile_of_project(project))
            .unwrap_or_else(|| self.browser_project_workspace_profile(profile_id))
    }

    /// The same while no Space has a say.
    pub(crate) fn browser_project_workspace_profile(&self, profile_id: BrowserProfileId) -> String {
        browser_cef_profile_for_workspace(
            profile_id,
            self.browser_project_workspace_id().as_deref(),
        )
    }

    /// The workspace whose sign-ins the open project's Browser uses; `None` for the default one.
    fn browser_project_workspace_id(&self) -> Option<String> {
        let joined_workspace = self
            .browser_tabs_project_id
            .as_deref()
            .and_then(|id| ghostex_gx_core::ProjectKey::parse_workspace_project_id(id.trim()))
            .filter(|project| project.machine.is_local())
            .filter(|project| self.gx_store_local_project_joined(&project.project_id))
            .and_then(|project| self.gx_store_local_project_workspace_id(&project.project_id));
        match joined_workspace {
            Some(workspace_id) => self
                .gx_store_workspaces_state()
                .filter(|state| state.default_id() != workspace_id)
                .map(|_| workspace_id),
            None => self.gx_store_window_non_default_workspace_id(),
        }
    }

    /// Whose saved sign-ins a Browser tab uses, when they are not this computer's own: the remote
    /// computer's of a remote project's tab, else the project's workspace's. `None` for the default
    /// workspace, for an extra Browser profile here (it belongs to no workspace) and for a claude.ai
    /// page signed in as one of the Claude accounts.
    ///
    /// CDXC:Browser 2026-12-19 DECISION:
    /// User (Q1986, picked "Keep separate, say so in the tab"; Q1996, picked "A small logo on the Profile button"): sign-ins stay separate per computer, and the toolbar's Profile button wears the small logo of the computer they belong to, with "Sign-ins: <name>" as its tooltip and as the first row of its menu. Work projects show Work's icon and name the same way; the default workspace's projects on this computer show nothing new. The logo at the left of the address bar cannot say this: it names the computer the page loads from (CDXC:Browser 2026-11-15), which for a public site is this one.
    pub(crate) fn browser_tab_sign_ins_mark(&self, tab: &BrowserTab) -> Option<ComputerMark> {
        if let Some(machine_id) = tab.remote_machine_id.as_deref() {
            return Some(self.browser_source_mark(Some(machine_id)));
        }
        if tab.profile_id != BrowserProfileId::default_profile()
            || self.browser_tab_uses_claude_account(tab.id)
        {
            return None;
        }
        let project = self.browser_tabs_project_id.as_deref();
        if let Some(name) = project.and_then(|project| self.space_sign_ins_name(project)) {
            let asset = "titlebar/user.svg";
            return Some(ComputerMark {
                icon: ComputerGlyph::bare(asset),
                name,
            });
        }
        let workspace_id = self.browser_project_workspace_id()?;
        let workspace = self
            .gx_store_workspaces_state()?
            .workspaces
            .get(&workspace_id)?;
        Some(ComputerMark {
            icon: ComputerGlyph::bare(workspace_icon_asset(workspace.icon_id())),
            name: workspace.name.clone(),
        })
    }

    /// True when `profile` can create a browser now. A workspace profile whose
    /// disk-backed context is still initializing returns false and re-runs the
    /// Browser and website-view reconcile when CEF reports it initialized.
    pub(crate) fn prepare_workspace_browser_context(
        &mut self,
        profile: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !cef::cef_profile_is_workspace(profile) {
            return true;
        }
        let receiver = match cef::prepare_workspace_browser_context(profile) {
            Ok(WorkspaceBrowserContextState::Ready) => return true,
            Ok(WorkspaceBrowserContextState::RuntimeNotReady) => return false,
            Ok(WorkspaceBrowserContextState::Pending(receiver)) => receiver,
            Err(error) => {
                support_logs::append(
                    support_logs::GpuiSupportLog::CrashReports,
                    "gpui.workspaceBrowserContext.failed",
                    serde_json::json!({ "error": error.to_string() }),
                );
                return false;
            }
        };
        if !WORKSPACE_BROWSER_CONTEXT_WAITS
            .with(|waits| waits.borrow_mut().insert(profile.to_string()))
        {
            return false;
        }
        let profile = profile.to_string();
        cx.spawn(async move |this, cx| {
            let timer = cx
                .background_executor()
                .timer(WORKSPACE_BROWSER_CONTEXT_WAIT)
                .fuse();
            let mut receiver = receiver.fuse();
            futures::pin_mut!(timer);
            let outcome = futures::select! {
                result = receiver => Some(result.unwrap_or(false)),
                _ = timer => None,
            };
            WORKSPACE_BROWSER_CONTEXT_WAITS.with(|waits| waits.borrow_mut().remove(&profile));
            if outcome != Some(true) {
                // Not ready in time or failed: the next reconcile asks again and
                // waits on the same context; no memory-backed context is used.
                support_logs::append(
                    support_logs::GpuiSupportLog::CrashReports,
                    "gpui.workspaceBrowserContext.notReady",
                    serde_json::json!({ "timedOut": outcome.is_none() }),
                );
                return;
            }
            let _ = this.update_in(cx, |app, window, cx| {
                if app.active_mode == TitlebarMode::Browser
                    && app
                        .project_editor_shell
                        .is_mode_awake(TitlebarMode::Browser)
                {
                    app.sync_active_browser_tab_to_surface(window, cx);
                }
                app.reload_open_project_browser_tabs_on_startup(cx);
                app.ensure_project_workarea_runtime_cef_surfaces_for_current_context(cx);
                app.start_waiting_parked_browser_pages(cx);
                cx.notify();
            });
        })
        .detach();
        false
    }
}
