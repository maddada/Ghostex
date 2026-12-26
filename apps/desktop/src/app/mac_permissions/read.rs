//! What macOS allows right now, read off the main thread: one row per permission in use, and the
//! step in System Settings that is still to do for it.
//!
//! CDXC:MacPermissions 2026-12-24 WHY: a running app keeps the answer it got when it started, for
//! the screen, the microphone and Full Disk Access alike, so asking from inside Ghostex never shows
//! a permission that was just allowed. A fresh, short-lived copy of the app's own executable
//! (`--ghostex-permission-probe`) counts as Ghostex to macOS and sees what is on now; allowed there
//! and not here is "Needs restart". The same trick already serves SpaceO and Cua Driver
//! (helpers/os_cli/tool_permissions.rs).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use ghostex_gx_protocol::mac_permissions::{MacPermissionId, MacPermissionRow, MacPermissionState};
use ghostex_gx_protocol::remote_screen::{RemoteScreenPermissions, ScreenPermission};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::native::{self, MicrophoneGrant};
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::os_cli::command_exec::*;
use crate::app::helpers::os_cli::cua_driver_status::*;
use crate::app::helpers::os_cli::folder_stats_and_zmx::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::os_cli::spaceo_status::*;
use crate::app::helpers::os_cli::tool_permissions::*;

const PROBE_ARGUMENT: &str = "--ghostex-permission-probe";
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const RPC_TIMEOUT: Duration = Duration::from_secs(10);

const FOLDERS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";
const MICROPHONE_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";
const LOGIN_ITEMS_URL: &str = "x-apple.systempreferences:com.apple.LoginItems-Settings.extension";

/// What only the app knows, handed to a read that runs off the main thread.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Facts {
    pub(super) remote_screen_on: bool,
    pub(super) freefall_on: bool,
}

/// The step to do in System Settings: which list, and what to say beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ListStep {
    pub(super) url: &'static str,
    /// The app to drag into the list.
    pub(super) bundle: PathBuf,
    pub(super) title: String,
    pub(super) body: &'static str,
    pub(super) drag: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RowReading {
    pub(super) row: MacPermissionRow,
    /// `None` when nothing is missing, or macOS asks for it itself.
    pub(super) step: Option<ListStep>,
}

/// The permissions Ghostex holds itself, as one process sees them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct OwnGrants {
    screen: Option<bool>,
    /// The mouse and keyboard, and what other apps show.
    control: Option<bool>,
    folders: Option<bool>,
    microphone: Option<bool>,
    /// macOS has asked for the microphone before.
    microphone_asked: bool,
}

impl OwnGrants {
    fn of_this_process() -> Self {
        let microphone = native::microphone();
        Self {
            screen: Some(native::may_record_screen()),
            control: Some(native::may_control_apps()),
            folders: may_open_every_folder(),
            microphone: Some(microphone == MicrophoneGrant::Allowed),
            microphone_asked: microphone != MicrophoneGrant::NeverAsked,
        }
    }

    fn of_a_fresh_process() -> Option<Self> {
        let executable = std::env::current_exe().ok()?;
        let output = gpui_run_command_with_captured_output_timeout(
            &executable,
            &[PROBE_ARGUMENT],
            PROBE_TIMEOUT,
            4 * 1024,
        )
        .ok()
        .filter(|output| output.success)?;
        serde_json::from_str(output.stdout.trim()).ok()
    }
}

/// `main`'s first line on a Mac: started as the probe, this prints its answer and ends before
/// there is an app.
pub(crate) fn answer_permission_probe_instead_of_app() {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(PROBE_ARGUMENT)) {
        return;
    }
    println!("{}", json!(OwnGrants::of_this_process()));
    std::process::exit(0);
}

/// Whether macOS lets this process open every folder.
///
/// CDXC:MacPermissions 2026-12-24 WHY: macOS has no call that says it, so apps try a file that only
/// Full Disk Access opens. The one everybody used, the user's own `TCC.db`, is gone on macOS 27
/// (a Mac on 27.2.1 has no such file, so the check could never answer); the system's `TCC.db` is
/// there on every version, readable to all by its mode, and refused without the permission.
pub(crate) fn may_open_every_folder() -> Option<bool> {
    match std::fs::File::open("/Library/Application Support/com.apple.TCC/TCC.db") {
        Ok(_) => Some(true),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Some(false),
        Err(_) => None,
    }
}

/// What a fresh process may do against what this running one can.
fn own_state(fresh: Option<bool>, running: Option<bool>) -> MacPermissionState {
    match (fresh, running) {
        (Some(true), Some(false)) => MacPermissionState::NeedsRestart,
        (Some(true), _) => MacPermissionState::Allowed,
        (Some(false), _) => MacPermissionState::NotAllowed,
        (None, _) => MacPermissionState::Unknown,
    }
}

/// One row for a tool that needs both the screen and the controls: the worse of the two.
fn both(screen: GpuiToolPermissionState, control: GpuiToolPermissionState) -> MacPermissionState {
    use GpuiToolPermissionState::*;
    match (screen, control) {
        (NotGranted, _) | (_, NotGranted) => MacPermissionState::NotAllowed,
        (NeedsRestart, _) | (_, NeedsRestart) => MacPermissionState::NeedsRestart,
        (Granted, Granted) => MacPermissionState::Allowed,
        _ => MacPermissionState::Unknown,
    }
}

/// Reads the rows of `ids` that are in use, all at once: the tools' own checks take seconds.
pub(super) fn read(ids: &[MacPermissionId], facts: Facts) -> Vec<RowReading> {
    let own = ids
        .iter()
        .any(|id| id.held_by_ghostex())
        .then(OwnGrants::of_a_fresh_process)
        .flatten();
    std::thread::scope(|scope| {
        let reads: Vec<_> = ids
            .iter()
            .map(|id| scope.spawn(move || read_row(*id, own, facts)))
            .collect();
        reads
            .into_iter()
            .filter_map(|read| read.join().ok().flatten())
            .collect()
    })
}

fn read_row(id: MacPermissionId, own: Option<OwnGrants>, facts: Facts) -> Option<RowReading> {
    let row = |state, refused, step| {
        Some(RowReading {
            row: MacPermissionRow { id, state, refused },
            step,
        })
    };
    match id {
        MacPermissionId::Freefall if !facts.freefall_on => None,
        MacPermissionId::Screenshots | MacPermissionId::Freefall | MacPermissionId::Folders => {
            let running = OwnGrants::of_this_process();
            let own = own.unwrap_or_default();
            let (fresh, running, url) = match id {
                MacPermissionId::Folders => (own.folders, running.folders, FOLDERS_URL),
                MacPermissionId::Freefall => {
                    let (allowed, list) = freefall_needs(own);
                    // Its helper starts when Freefall is turned on, so it has what a fresh
                    // process has and never waits for Ghostex to restart.
                    (allowed, allowed, list_url(list))
                }
                _ => (
                    own.screen,
                    running.screen,
                    GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL,
                ),
            };
            let mut state = own_state(fresh, running);
            let old_copy = fresh.is_some_and(|allowed| {
                own_requirement()
                    .is_some_and(|copy| super::kept::belongs_to_another_copy(id, copy, allowed))
            });
            if old_copy {
                state = MacPermissionState::OutOfDate;
            }
            let step = state
                .missing()
                .then(|| drag_step(url, own_bundle(), "Ghostex", old_copy));
            row(state, false, step)
        }
        MacPermissionId::Microphone => {
            let running = OwnGrants::of_this_process();
            let state = own_state(own.and_then(|own| own.microphone), running.microphone);
            let refused = state.missing() && own.is_some_and(|own| own.microphone_asked);
            let step = refused.then(|| {
                switch_step(
                    MICROPHONE_URL,
                    "It's already in the list. macOS only asks once.",
                )
            });
            row(state, refused, step)
        }
        MacPermissionId::Notifications => {
            let status = native::notifications();
            use GpuiMacOSNotificationAuthorizationStatus::*;
            let state = match status {
                Authorized | Provisional => MacPermissionState::Allowed,
                Denied | NotDetermined => MacPermissionState::NotAllowed,
                _ => MacPermissionState::Unknown,
            };
            let refused = status == Denied;
            let step = refused.then(|| {
                switch_step(
                    GPUI_MACOS_NOTIFICATION_SETTINGS_URL,
                    "Pick Ghostex in the list, then switch on Allow notifications.",
                )
            });
            row(state, refused, step)
        }
        MacPermissionId::StartWithMac => {
            let plist = login_item()?;
            let state = match native::login_item_runs(&plist) {
                Some(true) => MacPermissionState::Allowed,
                Some(false) => MacPermissionState::NotAllowed,
                None => MacPermissionState::Unknown,
            };
            let step = state.missing().then(|| {
                switch_step(
                    LOGIN_ITEMS_URL,
                    "It's in the lower list, with the apps that work in the background.",
                )
            });
            row(state, false, step)
        }
        MacPermissionId::RemoteScreen => {
            if !facts.remote_screen_on {
                return None;
            }
            let Some(helper) = read_screen_helper() else {
                return row(MacPermissionState::Unknown, false, None);
            };
            let next = helper.permissions.next_missing();
            let state = match next {
                None => MacPermissionState::Allowed,
                Some(_) if helper.changed_signature => MacPermissionState::OutOfDate,
                Some(_) => MacPermissionState::NotAllowed,
            };
            let step = next.map(|next| {
                drag_step(
                    list_url(next),
                    helper.bundle,
                    "GhostexScreen",
                    helper.changed_signature,
                )
            });
            row(state, false, step)
        }
        MacPermissionId::ComputerUse => {
            let path = gpui_cua_driver_executable_path()?;
            let app = Path::new("/Applications/CuaDriver.app");
            let status = gpui_cua_driver_permission_status(Some(&path), gpui_is_dir(app));
            let step = next_of(status.screen_recording, status.accessibility)
                .map(|next| drag_step(list_url(next), app.to_path_buf(), "Cua Driver", false));
            row(
                both(status.screen_recording, status.accessibility),
                false,
                step,
            )
        }
        MacPermissionId::Spaceo => {
            let path = gpui_spaceo_executable_path()?;
            let report = gpui_spaceo_permission_report(&path);
            let step = next_of(report.screen_recording, report.accessibility)
                .map(|next| drag_step(list_url(next), path, "spaceo", false));
            row(
                both(report.screen_recording, report.accessibility),
                false,
                step,
            )
        }
        MacPermissionId::Unknown => None,
    }
}

/// Whether Freefall has both the screen and the controls, and the list to open for it.
fn freefall_needs(own: OwnGrants) -> (Option<bool>, ScreenPermission) {
    let list = if own.screen == Some(false) {
        ScreenPermission::Recording
    } else {
        ScreenPermission::Accessibility
    };
    let allowed = own
        .screen
        .zip(own.control)
        .map(|(screen, control)| screen && control);
    (allowed, list)
}

fn next_of(
    screen: GpuiToolPermissionState,
    control: GpuiToolPermissionState,
) -> Option<ScreenPermission> {
    let off = |state| state == GpuiToolPermissionState::NotGranted;
    RemoteScreenPermissions {
        screen_recording: !off(screen),
        accessibility: !off(control),
    }
    .next_missing()
}

fn list_url(list: ScreenPermission) -> &'static str {
    match list {
        ScreenPermission::Recording => GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL,
        ScreenPermission::Accessibility => GPUI_MACOS_ACCESSIBILITY_PREFERENCES_URL,
    }
}

/// The list to show for a row that is already on (Show in System Settings).
pub(super) fn first_list_url(id: MacPermissionId) -> Option<&'static str> {
    Some(match id {
        MacPermissionId::Screenshots
        | MacPermissionId::RemoteScreen
        | MacPermissionId::ComputerUse
        | MacPermissionId::Spaceo
        | MacPermissionId::Freefall => GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL,
        MacPermissionId::Microphone => MICROPHONE_URL,
        MacPermissionId::Notifications => GPUI_MACOS_NOTIFICATION_SETTINGS_URL,
        MacPermissionId::Folders => FOLDERS_URL,
        MacPermissionId::StartWithMac => LOGIN_ITEMS_URL,
        MacPermissionId::Unknown => return None,
    })
}

fn drag_step(url: &'static str, bundle: PathBuf, app: &str, old_copy: bool) -> ListStep {
    let (title, body) = if old_copy {
        (
            format!("Remove the old {app}"),
            "It's from an older version. Click it in the list, then the minus button. Then drag this icon in.",
        )
    } else {
        (
            format!("Drag {app} into the list"),
            "macOS switches it on. Already there? Just switch it on.",
        )
    };
    ListStep {
        url,
        bundle,
        title,
        body,
        drag: true,
    }
}

fn switch_step(url: &'static str, body: &'static str) -> ListStep {
    ListStep {
        url,
        bundle: own_bundle(),
        title: "Switch Ghostex on".to_string(),
        body,
        drag: false,
    }
}

/// The app macOS lists for this process.
pub(super) fn own_bundle() -> PathBuf {
    static BUNDLE: OnceLock<PathBuf> = OnceLock::new();
    BUNDLE
        .get_or_init(|| {
            let executable = std::env::current_exe().unwrap_or_default();
            executable
                .ancestors()
                .find(|path| path.extension().is_some_and(|extension| extension == "app"))
                .map(Path::to_path_buf)
                .unwrap_or(executable)
        })
        .clone()
}

/// This copy's designated requirement: what macOS ties a permission to.
/// SEE-ALSO: `requirement` in server/src/remote_screen/permissions.rs, the same for GhostexScreen.
fn own_requirement() -> Option<&'static str> {
    static REQUIREMENT: OnceLock<Option<String>> = OnceLock::new();
    REQUIREMENT
        .get_or_init(|| {
            let bundle = own_bundle();
            let output = gpui_run_command_with_captured_output_timeout(
                Path::new("/usr/bin/codesign"),
                &["-dr-", bundle.to_str()?],
                Duration::from_secs(10),
                16 * 1024,
            )
            .ok()
            .filter(|output| output.success)?;
            output
                .combined_text()
                .lines()
                .find_map(|line| line.strip_prefix("designated => ").map(str::to_string))
        })
        .as_deref()
}

/// Ghostex's login item, when Start with this Mac put one there. A separate profile keeps its own
/// elsewhere, and macOS never runs that one.
/// SEE-ALSO: `location` in server/src/computer_startup/login_entry_macos.rs.
fn login_item() -> Option<PathBuf> {
    if ghostex_paths::uses_separate_profile() {
        return None;
    }
    let plist = ghostex_paths::user_home_dir()
        .join("Library/LaunchAgents")
        .join(format!(
            "{}gxserver-at-login.plist",
            ghostex_paths::launchd_label_prefix(0)
        ));
    plist.is_file().then_some(plist)
}

/// GhostexScreen's own answer, through this Mac's gxserver (`guide_probe` in
/// server/src/remote_screen/permissions.rs).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScreenHelper {
    bundle: PathBuf,
    permissions: RemoteScreenPermissions,
    changed_signature: bool,
    #[serde(default)]
    persistent_content_capture: bool,
}

/// GhostexScreen is signed so that macOS lists it under Remote Desktop too, which ends the monthly
/// question about recording. macOS never says whether that switch is on, so it is no row here: the
/// Remote screen guide asks to check it once (CDXC:RemoteScreen 2026-12-22 in
/// server/src/remote_screen/permissions.rs).
pub(super) fn has_remote_desktop_switch() -> bool {
    read_screen_helper().is_some_and(|helper| helper.persistent_content_capture)
}

fn read_screen_helper() -> Option<ScreenHelper> {
    let answer = gpui_gxserver_rpc_result(
        "/api/remoteScreenAskPermissions",
        &json!({ "probeGuide": true }),
        RPC_TIMEOUT,
    )
    .ok()?;
    serde_json::from_value(answer).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use MacPermissionState::*;

    #[test]
    fn allowed_to_a_fresh_copy_and_not_to_this_one_needs_a_restart() {
        assert_eq!(own_state(Some(true), Some(false)), NeedsRestart);
        assert_eq!(own_state(Some(true), Some(true)), Allowed);
        assert_eq!(own_state(Some(true), None), Allowed);
        // Switched off while Ghostex runs: this process still has it, the next one won't.
        assert_eq!(own_state(Some(false), Some(true)), NotAllowed);
        assert_eq!(own_state(None, Some(true)), Unknown);
    }

    #[test]
    fn freefall_goes_through_the_screen_list_first() {
        let own = |screen, control| OwnGrants {
            screen: Some(screen),
            control: Some(control),
            ..OwnGrants::default()
        };
        let needs = |screen, control| freefall_needs(own(screen, control));
        assert_eq!(
            needs(false, false),
            (Some(false), ScreenPermission::Recording)
        );
        assert_eq!(
            needs(true, false),
            (Some(false), ScreenPermission::Accessibility)
        );
        assert_eq!(needs(true, true).0, Some(true));
        assert_eq!(freefall_needs(OwnGrants::default()).0, None);
    }

    #[test]
    fn a_tool_is_allowed_only_with_both_lists() {
        use GpuiToolPermissionState as Tool;
        assert_eq!(both(Tool::Granted, Tool::Granted), Allowed);
        assert_eq!(both(Tool::NeedsRestart, Tool::NotGranted), NotAllowed);
        assert_eq!(both(Tool::NeedsRestart, Tool::Granted), NeedsRestart);
        assert_eq!(both(Tool::Granted, Tool::Unknown), Unknown);
        assert_eq!(
            next_of(Tool::NotGranted, Tool::NotGranted),
            Some(ScreenPermission::Recording)
        );
        assert_eq!(
            next_of(Tool::NeedsRestart, Tool::NotGranted),
            Some(ScreenPermission::Accessibility)
        );
        assert_eq!(next_of(Tool::Granted, Tool::Unknown), None);
    }

    #[test]
    fn an_entry_of_an_older_copy_is_removed_first() {
        let step = drag_step(FOLDERS_URL, PathBuf::from("/A.app"), "Ghostex", true);
        assert_eq!(step.title, "Remove the old Ghostex");
        assert!(step.drag);
    }
}
