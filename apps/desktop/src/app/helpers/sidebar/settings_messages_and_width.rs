// C1 wave-1 deferred split: apps/desktop/src/app/helpers/sidebar.rs (~4.1k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds app-modal sidebar state message builders, theme/session-chat settings readers, sidebar width persistence, and JSON/workarea helpers.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-1 extraction: stateless helper functions moved verbatim out of
// main.rs (pure move, no logic changes). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{fs, path::Path, time::Duration};

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::Window;

use crate::app::consts::*;
use crate::app::helpers::board_gxserver::projects_and_previous_sessions::*;
use crate::app::helpers::board_gxserver::sidebar_state::*;
use crate::app::helpers::project::contract_and_paths::*;
use crate::app::helpers::project::project_settings::*;
use crate::app::helpers::sidebar::runtime_settings::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::chrome_tints::*;
use crate::app::helpers::titlebar::titlebar_actions::*;
use crate::app::helpers::window_glass::*;
use crate::app::helpers::work_area_frame::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::shared_settings;

pub(crate) fn gpui_app_modal_sidebar_state_message(
    latest_snapshot: Option<&GpuiProjectSnapshot>,
) -> serde_json::Value {
    gpui_app_modal_sidebar_state_message_for_active_project_id(
        gpui_active_project_id_from_snapshot(latest_snapshot),
    )
}

pub(crate) fn gpui_app_modal_sidebar_state_message_for_active_project_id(
    active_project_id: Option<&str>,
) -> serde_json::Value {
    let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
    gpui_app_modal_sidebar_state_message_from_settings_snapshot_for_active_project_id(
        &settings_snapshot,
        active_project_id,
    )
}

fn gpui_app_modal_sidebar_state_message_from_settings_snapshot_for_active_project_id(
    settings_snapshot: &shared_settings::SharedSidebarSettingsSnapshot,
    active_project_id: Option<&str>,
) -> serde_json::Value {
    gpui_app_modal_sidebar_state_message_from_gxserver_hydrate(
        settings_snapshot,
        &gpui_fetch_app_modal_gxserver_hydrate(active_project_id),
    )
}

/// The parts of the app-modal hydrate that come from gxserver. Settings themselves are local and are always read fresh when the message is assembled, so a held copy of this struct only ever lags on projects, agents, actions, Recent Projects, pinned prompts and session tags.
#[derive(Clone, PartialEq, Default)]
pub(crate) struct GpuiAppModalGxserverHydrate {
    pub(crate) active_project_id: Option<String>,
    agents: serde_json::Value,
    commands: serde_json::Value,
    global_commands: serde_json::Value,
    project_settings_projects: Vec<serde_json::Value>,
    recent_projects: Vec<serde_json::Value>,
    pinned_prompts: Vec<serde_json::Value>,
    custom_session_tags: Option<serde_json::Value>,
}

impl GpuiAppModalGxserverHydrate {
    pub(crate) fn waiting(active_project_id: Option<String>) -> Self {
        Self {
            active_project_id,
            agents: serde_json::json!([]),
            commands: serde_json::json!([]),
            global_commands: serde_json::json!([]),
            ..Self::default()
        }
    }
}

/// A settings change waiting on the background hydrate read (`app_modal_hydrate.rs`).
#[derive(Default)]
pub(crate) enum GpuiAppModalHydrateResend {
    #[default]
    Idle,
    /// The open modals get the read's data if it differs from `sent`, the data they were last given with the change (`None`: none).
    /// `stale`: a read was already running when the change came, so its answer can predate the change and one more read follows.
    Waiting {
        sent: Option<GpuiAppModalGxserverHydrate>,
        stale: bool,
    },
}

pub(crate) fn gpui_fetch_app_modal_gxserver_hydrate(
    active_project_id: Option<&str>,
) -> GpuiAppModalGxserverHydrate {
    /*
    CDXC:Settings 2026-06-24-11:14:
    The GPUI Settings modal host hydrates from the shared settings service snapshot, not a second ad hoc file read. The payload remains intentionally minimal for current GPUI parity, but it carries the saved settings object and service revision for both open-time hydration and post-save `sidebarState` refreshes.

    CDXC:StatusPet 2026-06-24-11:40:
    Settings hydration must no longer send empty launcher/action chrome. Mirror the shared SidebarApp agent and command button contract from real gxserver project metadata, and hydrate project settings rows only from real gxserver project/presentation metadata; do not invent project paths or custom buttons for the modal.

    CDXC:Projects 2026-06-24-12:27:
    The Rust app-modal hydrate reads Recent Projects from gxserver's
    `/api/listRecentProjects` contract. Keep the drawer empty when gxserver has
    no explicit parked rows; do not derive recent projects from inactive
    sessions, presentation labels, local paths, command text, or filesystem
    guesses.

    CDXC:ServerDaemon 2026-06-24-13:30:
    Hydrate Pinned Prompts from gxserver app-user-data every time the app-modal
    host opens or refreshes. Settings, Previous Sessions, and Running Sessions
    keep their existing stored-vs-transient behavior; this
    user-data modal field must not read or write the old GPUI-only
    product-state file.

    CDXC:AgentLauncher 2026-06-24-13:34:
    App-modal Settings action hydration uses the explicit active project id from the latest live sidebar snapshot when one exists, matching the SidebarApp gxserver runtime's project-scoped command owner selection. Quick/projectless, no-snapshot, and no-active-id hydrates keep the existing no-active-project behavior; an unknown explicit id returns default actions instead of silently using another project's custom commands.

    CDXC:AgentLauncher 2026-06-24-20:34:
    Agent/action HUD rows are read through gxserver's `/api/readSidebarHud` production projection. The app-modal host still reads project settings and Recent Projects from their existing gxserver contracts, but it no longer hand-normalizes custom agent/action metadata from `/api/listProjects`.
    */
    let domain_projects = gpui_gxserver_domain_projects(Duration::from_secs(2));
    let sidebar_hud =
        gpui_sidebar_hud_from_gxserver(Duration::from_secs(2), active_project_id).ok();
    let agents = sidebar_hud
        .as_ref()
        .map(|hud| hud.agents.clone())
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let commands = sidebar_hud
        .as_ref()
        .map(|hud| hud.commands.clone())
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let global_commands = sidebar_hud
        .as_ref()
        .map(|hud| hud.global_commands.clone())
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let project_settings_projects =
        gpui_project_settings_projects_from_domain_projects_or_presentation(&domain_projects);
    let recent_projects = gpui_gxserver_recent_projects(Duration::from_secs(2));
    let product_state = gpui_read_gxserver_app_user_data(Duration::from_secs(2));
    let pinned_prompts = product_state
        .pinned_prompts
        .iter()
        .map(gpui_pinned_prompt_value)
        .collect::<Vec<_>>();
    let custom_session_tags = gpui_read_gxserver_custom_session_tags(Duration::from_secs(2));
    GpuiAppModalGxserverHydrate {
        active_project_id: active_project_id.map(str::to_string),
        agents,
        commands,
        global_commands,
        project_settings_projects,
        recent_projects,
        pinned_prompts,
        custom_session_tags,
    }
}

pub(crate) fn gpui_app_modal_sidebar_state_message_from_gxserver_hydrate(
    settings_snapshot: &shared_settings::SharedSidebarSettingsSnapshot,
    hydrate: &GpuiAppModalGxserverHydrate,
) -> serde_json::Value {
    let settings_object = settings_snapshot.object().clone();
    let runtime_settings =
        sidebar_runtime_settings_snapshot_from_shared_settings(settings_snapshot);
    let completion_sound = settings_object
        .get("completionSound")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("two-tone-1")
        .to_string();
    let completion_sound_label = gpui_completion_sound_label(&completion_sound);
    let theme = gpui_app_modal_sidebar_theme_from_settings(&settings_object);
    let settings = serde_json::Value::Object(settings_object);
    let GpuiAppModalGxserverHydrate {
        agents,
        commands,
        global_commands,
        project_settings_projects,
        recent_projects,
        pinned_prompts,
        custom_session_tags,
        ..
    } = hydrate.clone();

    let mut message = serde_json::json!({
        "groups": [],
        "hud": {
            "activeSessionsSortMode": "lastActivity",
            "agentManagerZoomPercent": 100,
            "agents": agents,
            // GPUI uses the same shared picker and resolved Ghostex icons
            // store as the Swift app. Other platforms keep the section hidden
            // until they have an equivalent native app-icon implementation.
            "appIconPickerUnavailable": !cfg!(target_os = "macos"),
            "commands": commands,
            "globalCommands": global_commands,
            "commandSessionIndicators": [],
            "completionBellEnabled": false,
            "completionSound": completion_sound,
            "completionSoundLabel": completion_sound_label,
            "debuggingMode": runtime_settings.debugging_mode,
            "git": {
                "additions": 0,
                "aheadCount": 0,
                "behindCount": 0,
                "branch": null,
                "confirmSuggestedCommit": false,
                "deletions": 0,
                "files": [],
                "generateCommitBody": true,
                "hasCheckedGitHubRemote": false,
                "hasGitHubCli": false,
                "hasGitHubRemote": false,
                "hasOriginRemote": false,
                "hasUpstream": false,
                "hasWorkingTreeChanges": false,
                "isBusy": false,
                "isRepo": false,
                "isWorktree": false,
                "pr": null,
                "primaryAction": "commit",
            },
            "highlightedVisibleCount": 1,
            "isFocusModeActive": false,
            "pendingAgentIds": [],
            "projectSettingsProjects": project_settings_projects,
            "recentProjects": recent_projects,
            "settings": settings,
            "createSessionOnSidebarDoubleClick": false,
            "renameSessionOnDoubleClick": false,
            "theme": theme,
            "viewMode": "grid",
            "visibleCount": 1,
            "visibleSlotLabels": [],
            "windowGlassBlockedBySystem": window_glass_blocked_by_system(),
        },
        "pinnedPrompts": pinned_prompts,
        "previousSessions": [],
        "revision": settings_snapshot.revision(),
        "type": "hydrate",
    });
    if let Some(custom_session_tags) = custom_session_tags {
        message["customSessionTags"] = custom_session_tags;
    }
    message
}

pub(crate) fn gpui_app_modal_sidebar_theme_from_settings(
    settings: &serde_json::Map<String, serde_json::Value>,
) -> &'static str {
    match settings
        .get("sidebarTheme")
        .and_then(serde_json::Value::as_str)
    {
        Some("dark-1") => "dark-1",
        Some("dark-2") => "dark-2",
        Some("plain-light") => "plain-light",
        Some("system") => {
            if gpui_system_uses_light_appearance() {
                "plain-light"
            } else {
                "dark-2"
            }
        }
        Some("dark-green") => "dark-green",
        Some("dark-blue") => "dark-blue",
        Some("dark-red") => "dark-red",
        Some("dark-pink") => "dark-pink",
        Some("dark-orange") => "dark-orange",
        Some("light-blue") => "light-blue",
        Some("light-green") => "light-green",
        Some("light-pink") => "light-pink",
        Some("light-orange") => "light-orange",
        _ => "plain-dark",
    }
}

pub(crate) fn gpui_session_chat_theme_from_settings(
    settings: &serde_json::Map<String, serde_json::Value>,
) -> &'static str {
    shared_settings::effective_content_color_scheme(settings, "sessionChatTheme")
}

pub(crate) fn gpui_session_chat_uses_light_theme(
    settings: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    match gpui_session_chat_theme_from_settings(settings) {
        "light" => true,
        "system" => gpui_system_uses_light_appearance(),
        _ => false,
    }
}

/// CDXC:Theming 2026-09-22 DECISION:
/// User: the workarea header (the top bar) matches the theme too. Every surface that backs a GPUI
/// chat, the transcript, the header band over it, its fade ramp and the chat placeholders, reads
/// this one colour: the chat's own theme variant's work area colour (`work_area_background_for_variant`,
/// the chrome at the work area contrast stepped toward white), so a tinted preset carries into all of them at once.
pub(crate) fn gpui_session_chat_background_rgb(
    settings: &serde_json::Map<String, serde_json::Value>,
) -> u32 {
    let light = gpui_session_chat_uses_light_theme(settings);
    work_area_background_for_variant(settings, light)
}

/// CDXC:Workarea 2026-09-20 WHY:
/// With a view open the workarea has to hold the Agents column, the split divider and the view panel,
/// so the sidebar may only grow into what is left after all three (and the rail, which always sits
/// left of it).
pub(crate) fn current_sidebar_max_width(window: &Window, mode: TitlebarMode) -> f32 {
    let workspace_min_width = if mode.is_project_editor_mode() {
        workarea_min_width_beside_open_view()
    } else {
        WORKSPACE_MIN_WIDTH
    };
    let max_for_window = window.bounds().size.width.as_f32()
        - crate::app::sidebar_rail::RAIL_WIDTH
        - SIDEBAR_DIVIDER_WIDTH
        - workspace_min_width
        - WORK_AREA_FRAME_GUTTER_WIDTH;
    SIDEBAR_MAX_WIDTH
        .min(max_for_window)
        .max(sidebar_min_width())
}

/// The narrowest workarea that holds the Agents column, the split handle and the view panel, each
/// at its minimum.
pub(crate) fn workarea_min_width_beside_open_view() -> f32 {
    WORKAREA_AGENTS_COLUMN_MIN_WIDTH
        + WORKSPACE_SPLIT_HANDLE_THICKNESS
        + WORKAREA_VIEW_PANEL_MIN_WIDTH
}

/// Whether a window this wide holds the rail, the docked sidebar at its minimum with its divider and
/// the frame's gutter, and the workarea beside an open view at its minimum
/// (`GhostexGpuiApp::sync_sidebar_hidden_for_narrow_window`).
pub(crate) fn docked_sidebar_fits_beside_open_view(window_width: f32) -> bool {
    window_width
        >= crate::app::sidebar_rail::RAIL_WIDTH
            + sidebar_min_width()
            + SIDEBAR_DIVIDER_WIDTH
            + WORK_AREA_FRAME_GUTTER_WIDTH
            + workarea_min_width_beside_open_view()
}

pub(crate) fn clamp_sidebar_width(width: f32, max_width: f32) -> f32 {
    /*
    CDXC:Theming 2026-07-22:
    Sidebar and divider are separately painted normal-layout siblings. Keep
    their shared boundary on a whole logical point so 1x and Retina backing
    stores cannot expose a half-covered workspace-colored seam between them.
    */
    let min_width = sidebar_min_width();
    width
        .round()
        .clamp(min_width, max_width.floor().max(min_width))
}

pub(crate) fn read_sidebar_width_setting() -> Option<f32> {
    native_chrome_width("sidebarWidth")
}

pub(crate) fn read_sidebar_default_width_setting() -> Option<f32> {
    shared_settings::shared_sidebar_settings_snapshot()
        .sidebar_default_width_px()
        .map(|width| width.clamp(sidebar_min_width(), SIDEBAR_MAX_WIDTH))
}

pub(crate) fn persist_sidebar_width_setting(width: f32) {
    /*
    CDXC:Telemetry 2026-06-23-13:18:
    The GPUI settings write is limited to merging the finite numeric sidebarWidth into the existing native settings JSON object. Do not add project/session/browser/runtime fields here, and do not persist paths, names, command text, URLs, page titles, terminal content, tokens, cookies, secrets, stdout/stderr, or raw CEF/sidebar payloads from GPUI state.
    */
    let Some(number) = serde_json::Number::from_f64(width as f64) else {
        return;
    };
    write_native_chrome_number_setting("sidebarWidth", number);
}

/// Merges one number into the native settings file (`sidebarWidth`, the Beads view's
/// `beadsDetailsWidth`) and replaces the file in one step.
///
/// CDXC:Settings 2026-11-13 WHY: PR #599 added a second width to this file and saved it with a
/// plain `fs::write`, like `sidebarWidth`; a crash or a second save in the middle of that write left
/// a half-written file that reads as no settings at all, losing every saved width. Both now write a
/// temporary file and rename it over the old one (`write_durably`).
pub(crate) fn write_native_chrome_number_setting(key: &str, number: serde_json::Number) {
    let path = native_chrome_settings_path();
    let mut settings = read_json_object(&path).unwrap_or_default();
    settings.insert(key.to_string(), serde_json::Value::Number(number));
    if let Ok(data) = serde_json::to_vec_pretty(&serde_json::Value::Object(settings)) {
        let _ = ghostex_paths::durable_file::write_durably(&path, &data);
    }
}

pub(crate) fn read_json_number_field(path: &Path, key: &str) -> Option<f32> {
    let object = read_json_object(path)?;
    json_value_to_f32(object.get(key)?)
}

pub(crate) fn read_json_object(path: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    let text = fs::read_to_string(path).ok()?;
    match serde_json::from_str::<serde_json::Value>(&text).ok()? {
        serde_json::Value::Object(object) => Some(object),
        _ => None,
    }
}

pub(crate) fn json_value_to_f32(value: &serde_json::Value) -> Option<f32> {
    let number = match value {
        serde_json::Value::Number(number) => number.as_f64()?,
        serde_json::Value::String(text) => text.parse::<f64>().ok()?,
        _ => return None,
    };
    number.is_finite().then_some(number as f32)
}

pub(crate) fn project_scoped_workarea_availability_from_latest_sidebar_snapshot(
    latest_snapshot: Option<&GpuiProjectSnapshot>,
    fallback_availability: ProjectScopedWorkareaAvailability,
) -> ProjectScopedWorkareaAvailability {
    latest_snapshot.map_or(fallback_availability, |snapshot| {
        snapshot.titlebar_availability()
    })
}
