use std::{
    collections::{HashMap, HashSet},
    env,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::Result;

use crate::app::consts::*;
#[cfg(target_os = "macos")]
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::os_cli::folder_stats_and_zmx::*;
use crate::app::helpers::os_cli::spawn_reaped::*;
use crate::app::helpers::project::editor_launch::*;
#[cfg(any(target_os = "windows", test))]
use crate::app::helpers::project::open_target_scan::*;
use crate::app::helpers::sidebar::native_action_types::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSessionAttentionNotificationCandidate {
    pub(crate) body: String,
    pub(crate) icon_data_url: Option<String>,
    pub(crate) session_id: String,
    pub(crate) subtitle: Option<String>,
    pub(crate) title: String,
}

#[derive(Debug, Default)]
pub(crate) struct GpuiSessionAttentionNotificationRateLimiter {
    pub(crate) global_window_count: usize,
    pub(crate) global_window_started_at: Option<Instant>,
    pub(crate) session_last_sent_at: HashMap<String, Instant>,
}

impl GpuiSessionAttentionNotificationRateLimiter {
    pub(crate) fn consume(&mut self, session_id: &str, now: Instant) -> bool {
        if self
            .session_last_sent_at
            .get(session_id)
            .is_some_and(|previous| {
                now.duration_since(*previous) < GPUI_SESSION_ATTENTION_NOTIFICATION_SESSION_COOLDOWN
            })
        {
            return false;
        }

        if self.global_window_started_at.is_none_or(|started_at| {
            now.duration_since(started_at) >= GPUI_SESSION_ATTENTION_NOTIFICATION_GLOBAL_WINDOW
        }) {
            self.global_window_started_at = Some(now);
            self.global_window_count = 0;
        }
        if self.global_window_count >= GPUI_SESSION_ATTENTION_NOTIFICATION_GLOBAL_LIMIT {
            return false;
        }

        self.global_window_count += 1;
        self.session_last_sent_at
            .insert(session_id.to_string(), now);
        true
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuiMenuBarStatusItemState {
    pub(crate) attention_count: u64,
    pub(crate) available_count: u64,
    pub(crate) working_count: u64,
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct GpuiMenuBarStatusNativeSessionEntry {
    pub(crate) session_id: *const std::ffi::c_char,
    pub(crate) title: *const std::ffi::c_char,
    pub(crate) last_active_at: *const std::ffi::c_char,
    pub(crate) status: i32,
    pub(crate) order: u64,
}

pub(crate) fn gpui_session_attention_notification_candidates(
    previous: &GpuiSidebarSessionStatusIndicatorsState,
    next: &GpuiSidebarSessionStatusIndicatorsState,
) -> Vec<GpuiSessionAttentionNotificationCandidate> {
    /*
    CDXC:Notifications 2026-09-09 WHY:
    Startup publishes an empty placeholder before loading session rows, so suppressing only the first snapshot still replays historical attention as macOS banners.
    Require an observed non-attention row to transition into attention; rows first appearing during startup or reconnect establish their baseline silently.
    */
    let previous_session_statuses = previous
        .projects
        .iter()
        .flat_map(|project| project.sessions.iter())
        .map(|session| (session.session_id.as_str(), session.status))
        .collect::<HashMap<_, _>>();
    let mut emitted_session_ids = HashSet::new();
    let mut candidates = Vec::new();
    for project in &next.projects {
        for session in &project.sessions {
            if session.status != GpuiStatusIndicatorStatus::Attention
                || !previous_session_statuses
                    .get(session.session_id.as_str())
                    .is_some_and(|status| *status != GpuiStatusIndicatorStatus::Attention)
                || !emitted_session_ids.insert(session.session_id.as_str())
            {
                continue;
            }
            candidates.push(GpuiSessionAttentionNotificationCandidate {
                body: if project.title.trim().is_empty() {
                    "Ghostex".to_string()
                } else {
                    project.title.clone()
                },
                icon_data_url: project.icon_data_url.clone(),
                session_id: session.session_id.clone(),
                subtitle: None,
                title: session.title.clone(),
            });
        }
    }
    candidates
}

/// Applies an agent's final reply excerpt to a session attention notification candidate
/// (GitHub #1609): moves the project label into `subtitle` and places the plain-text excerpt in
/// `body` so macOS "Show previews" hides it normally when previews are disabled. When no excerpt
/// is available, leaves the candidate unchanged (project label in `body`, no `subtitle`).
pub(crate) fn apply_reply_preview_to_attention_candidate(
    candidate: &mut GpuiSessionAttentionNotificationCandidate,
    reply_preview: Option<&str>,
) {
    let Some(preview) = reply_preview
        .map(|text| text.replace('\0', ""))
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
    else {
        return;
    };
    let project_label = candidate.body.trim();
    if !project_label.is_empty() && candidate.subtitle.is_none() {
        candidate.subtitle = Some(project_label.to_string());
    }
    candidate.body = preview;
}

/// CDXC:Tray 2026-12-06 DECISION: user picked a helper program gxserver starts and stops for the
/// tray icon, and while the app is open the helper keeps today's menu bar item so the user never
/// sees two. The helper ships as GhostexTray.app in the app's gxserver package, and gxserver runs
/// it for the user's own server only (not for a test copy with its own GHOSTEX_HOME), so the app
/// leaves the menu bar to it exactly then. GHOSTEX_TRAY is read as gxserver reads it: `off` keeps
/// the app's item, and `on` gives a test copy the helper (and so no item of its own), helper
/// included when GHOSTEX_TRAY_HELPER points at a build of it.
/// SEE-ALSO: wanted in server/src/tray/supervisor.rs, package-macos-gxserver-bundles.sh.
#[cfg(target_os = "macos")]
pub(crate) fn gpui_tray_helper_owns_menu_bar() -> bool {
    static OWNS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OWNS.get_or_init(|| {
        match env::var("GHOSTEX_TRAY").ok().as_deref() {
            Some("off") | Some("0") => return false,
            Some("on") | Some("1") => {}
            _ if ghostex_paths::uses_separate_profile() => return false,
            _ => {}
        }
        if let Some(helper) = env::var_os("GHOSTEX_TRAY_HELPER") {
            return std::path::Path::new(&helper).is_file();
        }
        gpui_resolve_local_gxserver_binary()
            .and_then(|gxserver| Some(gxserver.parent()?.parent()?.to_path_buf()))
            .is_some_and(|package| {
                package
                    .join("GhostexTray.app/Contents/MacOS/ghostex-tray")
                    .is_file()
            })
    })
}

pub(crate) fn gpui_menu_bar_status_item_visible_state(
    state: &GpuiSidebarSessionStatusIndicatorsState,
) -> Option<GpuiMenuBarStatusItemState> {
    /*
    CDXC:StatusPet 2026-06-26-05:42:
    Match the macOS menu-bar visibility rule in pure Rust before calling AppKit: the saved hideMenuBarSessionStatusIndicators setting removes the status item, attention/working counts suppress the available count, and an idle available badge appears only when no action-state count is visible.

    CDXC:StatusPet 2026-06-26-05:44:
    Current macOS parity keeps the menu-bar item visible when the saved hide setting is false, even with zero sessions, because the button is the Running Agents dropdown target. Represent the empty case as an available-style count of 0.
    */
    if state.hide_menu_bar_indicators {
        return None;
    }
    #[cfg(target_os = "macos")]
    if gpui_tray_helper_owns_menu_bar() {
        return None;
    }
    if state.attention_count > 0 || state.working_count > 0 {
        return Some(GpuiMenuBarStatusItemState {
            attention_count: state.attention_count,
            available_count: 0,
            working_count: state.working_count,
        });
    }
    Some(GpuiMenuBarStatusItemState {
        attention_count: 0,
        available_count: state.available_count,
        working_count: 0,
    })
}

pub(crate) fn gpui_spawn_custom_workspace_editor_command(
    command: &GpuiCustomWorkspaceEditorCommand,
    project_path: &Path,
) -> Result<(), String> {
    let mut process = match &command.executable {
        GpuiCustomWorkspaceEditorExecutable::AbsolutePath(path) => std::process::Command::new(path),
        GpuiCustomWorkspaceEditorExecutable::PathSearch(executable) => {
            let mut process = std::process::Command::new("/usr/bin/env");
            process.arg(executable);
            process
        }
    };
    crate::restore_wayland_display_for_process_command(&mut process);
    for arg in &command.args {
        process.arg(arg);
    }
    process
        .arg(project_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn_reaped()
        .map_err(|_| "Configured editor could not open that project.".to_string())
}

pub(crate) fn gpui_spawn_workspace_editor_command(
    target: GpuiWorkspaceEditorTarget,
    project_path: &Path,
) -> Result<(), String> {
    let mut command = std::process::Command::new("/usr/bin/env");
    crate::restore_wayland_display_for_process_command(&mut command);
    command.arg(target.command);
    match target.launch_kind {
        GpuiWorkspaceEditorLaunchKind::DirectPath => {
            command.arg(project_path);
        }
        GpuiWorkspaceEditorLaunchKind::VscodeCompatible => {
            command.arg(project_path).arg("--reuse-window");
        }
        GpuiWorkspaceEditorLaunchKind::ZedCompatible => {
            command.arg(project_path).arg("--existing");
        }
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn_reaped()
        .map_err(|_| "Configured editor could not open that project.".to_string())
}

pub(crate) fn gpui_command_exists_on_path(command: &str) -> bool {
    if command.is_empty()
        || command.contains('/')
        || command.contains('\\')
        || command.chars().any(char::is_whitespace)
    {
        return false;
    }
    let Some(path_value) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path_value).any(|directory| {
        let candidate = directory.join(command);
        gpui_is_executable_file(&candidate)
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn gpui_macos_named_app_exists(app_name: &str) -> bool {
    let bundle_name = format!("{app_name}.app");
    [
        Some(PathBuf::from("/Applications")),
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Applications")),
        Some(PathBuf::from("/System/Applications")),
    ]
    .into_iter()
    .flatten()
    .any(|directory| directory.join(&bundle_name).is_dir())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn gpui_macos_named_app_exists(_app_name: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_reply_preview_moves_project_to_subtitle_and_sets_body() {
        let mut candidate = GpuiSessionAttentionNotificationCandidate {
            body: "No project".to_string(),
            icon_data_url: None,
            session_id: "s1".to_string(),
            subtitle: None,
            title: "Fix login redirect".to_string(),
        };
        apply_reply_preview_to_attention_candidate(
            &mut candidate,
            Some("Fixed the redirect check.\nAll tests pass."),
        );
        assert_eq!(candidate.title, "Fix login redirect");
        assert_eq!(candidate.subtitle.as_deref(), Some("No project"));
        assert_eq!(candidate.body, "Fixed the redirect check.\nAll tests pass.");
    }

    #[test]
    fn apply_reply_preview_keeps_project_body_when_preview_absent_or_blank() {
        let mut candidate = GpuiSessionAttentionNotificationCandidate {
            body: "Ghostex".to_string(),
            icon_data_url: None,
            session_id: "s1".to_string(),
            subtitle: None,
            title: "Build check".to_string(),
        };
        apply_reply_preview_to_attention_candidate(&mut candidate, None);
        assert_eq!(candidate.subtitle, None);
        assert_eq!(candidate.body, "Ghostex");

        apply_reply_preview_to_attention_candidate(&mut candidate, Some("  \0 \n "));
        assert_eq!(candidate.subtitle, None);
        assert_eq!(candidate.body, "Ghostex");
    }
}
