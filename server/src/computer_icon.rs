//! `/api/computerIcon` and `/api/setComputerIcon`: the icon this computer wears in every client's
//! sidebar and Settings, kept here so the desktop app on this computer, another computer connected
//! to it and a phone all show the same one (CDXC:RemoteMachines 2026-11-12 in gx-core
//! computer_icons.rs).
//!
//! CDXC:RemoteMachines 2026-11-12 WHY:
//! A computer's name lives in each client's own list (`remoteMachines` on a desktop, the phone's saved computers), so an icon stored there would differ per device. gxserver keeps it in its state folder instead (`computer-icon.json`), not in the settings file, which only the app writes: a computer that runs only gxserver can still be given an icon from another computer. The answer also says what kind of computer this is (`laptop` when it has a battery, else `desktop`; unknown on Windows), which the unpicked icon follows.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::{
    domain::read_domain_rpc_params,
    protocol::{rpc_error, rpc_success},
    server::{routed_json, AppState, RoutedResponse},
};

pub(crate) const COMPUTER_ICON_ENDPOINTS: &[&str] = &[
    "/api/computerIcon",
    "/api/setComputerIcon",
    "/api/setComputerShortName",
    "/api/setComputerLetters",
];

const ICON_FILE_NAME: &str = "computer-icon.json";

/// CDXC:RemoteMachines 2026-12-05 WHY: the short name picked for this computer (gx-core
/// computer_short_names.rs) is kept beside its icon, for the icon's reasons above, and answered
/// with it (`shortName`), so a client that reads the icon reads the name in the same call; an
/// older client ignores the field and an older gxserver answers none (the client then uses the
/// default it makes from the name).
const SHORT_NAME_FILE_NAME: &str = "computer-short-name.json";

fn short_name_file(state_dir: &Path) -> PathBuf {
    state_dir.join(SHORT_NAME_FILE_NAME)
}

/// The short name picked for this computer, when one is saved.
fn read_short_name(state_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(short_name_file(state_dir)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let short_name = ghostex_gx_core::computer_short_names::clean_computer_short_name(
        value.get("shortName")?.as_str()?,
    );
    (!short_name.is_empty()).then_some(short_name)
}

/// Saves `short_name` (trimmed and cut to the longest a short name may be), or clears it when
/// it is empty.
fn write_short_name(state_dir: &Path, short_name: &str) -> Result<(), String> {
    let path = short_name_file(state_dir);
    let short_name = ghostex_gx_core::computer_short_names::clean_computer_short_name(short_name);
    if short_name.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!(
                "Could not clear this computer's short name: {error}"
            )),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(state_dir)
        .map_err(|error| format!("Could not save this computer's short name: {error}"))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, json!({ "shortName": short_name }).to_string())
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| format!("Could not save this computer's short name: {error}"))
}

/// CDXC:RemoteMachines 2026-12-24 WHY: the letters on this computer's icon (gx-core
/// computer_letters.rs) are kept beside the icon for its reasons, and answered with it
/// (`letters`). The field is there even when none are set: an answer without it comes from a
/// Ghostex that cannot keep letters, so the client keeps them on its own saved computer until that
/// one is updated. Setting an icon or a short name, which an older client does, leaves them alone.
const LETTERS_FILE_NAME: &str = "computer-letters.json";

/// The letters set on this computer's icon, when some are saved.
fn read_letters(state_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(state_dir.join(LETTERS_FILE_NAME)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let letters =
        ghostex_gx_core::computer_letters::clean_computer_letters(value.get("letters")?.as_str()?);
    (!letters.is_empty()).then_some(letters)
}

/// Saves `letters` (cut to what fits on the icon), or clears them when they are empty.
fn write_letters(state_dir: &Path, letters: &str) -> Result<(), String> {
    let path = state_dir.join(LETTERS_FILE_NAME);
    let letters = ghostex_gx_core::computer_letters::clean_computer_letters(letters);
    if letters.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!(
                "Could not clear the letters on this computer's icon: {error}"
            )),
            _ => Ok(()),
        };
    }
    let failed = |error| format!("Could not save the letters on this computer's icon: {error}");
    std::fs::create_dir_all(state_dir).map_err(failed)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, json!({ "letters": letters }).to_string())
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(failed)
}

fn icon_file(state_dir: &Path) -> PathBuf {
    state_dir.join(ICON_FILE_NAME)
}

/// The picked icon's id, when one is saved and still offered.
fn read_picked_icon(state_dir: &Path) -> Option<&'static str> {
    let text = std::fs::read_to_string(icon_file(state_dir)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    ghostex_gx_core::computer_icons::computer_icon(value.get("icon")?.as_str()?).map(|icon| icon.id)
}

/// Saves `icon` (an id from the picker's list), or clears the pick when it is empty.
fn write_picked_icon(state_dir: &Path, icon: &str) -> Result<(), String> {
    let path = icon_file(state_dir);
    if icon.trim().is_empty() {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("Could not clear this computer's icon: {error}"))
            }
            _ => Ok(()),
        };
    }
    let icon = ghostex_gx_core::computer_icons::computer_icon(icon)
        .ok_or_else(|| "That icon isn't one Ghostex offers.".to_string())?;
    std::fs::create_dir_all(state_dir)
        .map_err(|error| format!("Could not save this computer's icon: {error}"))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, json!({ "icon": icon.id }).to_string())
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| format!("Could not save this computer's icon: {error}"))
}

/// `laptop` when this computer has a battery, `desktop` when it has none, `None` when it can't be
/// told (Windows).
fn computer_kind() -> Option<&'static str> {
    static KIND: OnceLock<Option<&'static str>> = OnceLock::new();
    *KIND.get_or_init(|| {
        let laptop = has_battery()?;
        Some(if laptop {
            ghostex_gx_core::computer_icons::COMPUTER_KIND_LAPTOP
        } else {
            ghostex_gx_core::computer_icons::COMPUTER_KIND_DESKTOP
        })
    })
}

#[cfg(target_os = "macos")]
fn has_battery() -> Option<bool> {
    let output = std::process::Command::new("/usr/bin/pmset")
        .args(["-g", "batt"])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).contains("InternalBattery"))
}

#[cfg(target_os = "linux")]
fn has_battery() -> Option<bool> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;
    Some(entries.flatten().any(|entry| {
        std::fs::read_to_string(entry.path().join("type"))
            .is_ok_and(|kind| kind.trim().eq_ignore_ascii_case("battery"))
    }))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn has_battery() -> Option<bool> {
    None
}

fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

/// This computer's system logo, an id among gx-core's computer icons.
fn system_logo() -> &'static str {
    static LOGO: OnceLock<&'static str> = OnceLock::new();
    LOGO.get_or_init(|| {
        if platform() == "linux" {
            if running_in_wsl() {
                return "windows";
            }
            let release = std::fs::read_to_string("/etc/os-release")
                .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
                .unwrap_or_default();
            return ghostex_gx_core::computer_icons::linux_distribution_logo_from_os_release(
                &release,
            );
        }
        ghostex_gx_core::computer_icons::system_logo(Some(platform()), None).unwrap_or("linux")
    })
}

fn running_in_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"))
}

/// What every caller gets: the picked icon (`null` when none), the computer's kind, its system,
/// its system's logo, its picked short name and the letters on its icon (`null` when none).
fn answer(state_dir: &Path) -> Value {
    json!({
        "icon": read_picked_icon(state_dir),
        "shortName": read_short_name(state_dir),
        "letters": read_letters(state_dir),
        "kind": computer_kind(),
        "platform": platform(),
        "logo": system_logo(),
    })
}

pub(crate) async fn handle_computer_icon_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error("badRequest", error.message, Some(request_id)),
            );
        }
    };
    let state_dir = state.paths.app_state_dir.clone();
    let path = endpoint_path.clone();
    let result = tokio::task::spawn_blocking(move || match path.as_str() {
        "/api/setComputerIcon" => {
            let icon = params
                .get("icon")
                .and_then(Value::as_str)
                .unwrap_or_default();
            write_picked_icon(&state_dir, icon).map(|()| answer(&state_dir))
        }
        "/api/setComputerShortName" => {
            let short_name = params
                .get("shortName")
                .and_then(Value::as_str)
                .unwrap_or_default();
            write_short_name(&state_dir, short_name).map(|()| answer(&state_dir))
        }
        "/api/setComputerLetters" => {
            let letters = params
                .get("letters")
                .and_then(Value::as_str)
                .unwrap_or_default();
            write_letters(&state_dir, letters).map(|()| answer(&state_dir))
        }
        _ => Ok(answer(&state_dir)),
    })
    .await
    .unwrap_or_else(|error| Err(format!("Could not read this computer's icon: {error}")));
    match result.map(|mut result| {
        // Which computer answered, as its sessions' refs name it: a client can show the icon of a
        // worker whose computer lists no session any more.
        result["serverId"] = json!(state.metadata.server_id.as_str());
        result
    }) {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(message) => routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error("badRequest", message, Some(request_id)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_saved_cut_and_cleared() {
        let folder = tempfile::tempdir().expect("a folder");
        let state = folder.path().join("state");
        assert_eq!(answer(&state)["letters"], Value::Null);
        // The field is there without letters: it tells a client this Ghostex can keep them.
        assert!(answer(&state).get("letters").is_some());
        write_letters(&state, " 146 ").expect("saved");
        assert_eq!(answer(&state)["letters"], "14");
        write_letters(&state, "🚀x").expect("saved");
        assert_eq!(answer(&state)["letters"], "🚀");
        write_letters(&state, "漢字").expect("saved");
        assert_eq!(answer(&state)["letters"], "漢");
        write_letters(&state, "  ").expect("cleared");
        assert_eq!(answer(&state)["letters"], Value::Null);
        write_letters(&state, "").expect("clearing twice is fine");
    }

    #[test]
    fn an_older_clients_icon_and_name_changes_leave_the_letters() {
        let folder = tempfile::tempdir().expect("a folder");
        let state = folder.path();
        write_letters(state, "16").expect("saved");
        write_picked_icon(state, "apple").expect("saved");
        write_short_name(state, "Studio").expect("saved");
        write_picked_icon(state, "").expect("cleared");
        write_short_name(state, "").expect("cleared");
        assert_eq!(answer(state)["letters"], "16");
    }

    #[test]
    fn a_broken_letters_file_reads_as_none() {
        let folder = tempfile::tempdir().expect("a folder");
        for broken in ["", "{", "{\"letters\":14}", "{\"letters\":\"\"}"] {
            std::fs::write(folder.path().join(LETTERS_FILE_NAME), broken).expect("written");
            assert_eq!(answer(folder.path())["letters"], Value::Null);
        }
    }
}
