//! Settings saved by gxserver itself on a computer without the desktop app (a headless Linux box
//! that runs only gxserver), for `ghostex settings set` and the other CLI writes that go through
//! `updateSettingsPatch`.
//!
//! CDXC:Settings 2026-11-07 FIX:
//! User (Q1653, asked whether `settings set` may save through gxserver where the app never saved settings): "Yes, allow it there".
//! Issue #475: `ghostex settings set` on a headless computer answered "Ghostex desktop app is not running", because every settings write goes through the running app (CDXC:Settings 2026-09-09 DECISION in ghostex_cli/settings.rs) and that computer has no app at all, so nothing could ever change a setting there. That decision stays for every computer the desktop app saves settings on: with the app closed, the write still fails. gxserver saves a write itself only when no app is connected and the settings file is one no app ever wrote: there is none yet, or it is exactly what gxserver last saved (a hash kept in `headless-settings.json` beside gxserver's state). Once anything else saves the file (the app on its first start, Settings sync through the app, a person editing it), gxserver stops and the app is the one writer again. The value is saved as given, already checked against the Settings catalog by the CLI; none of the app's own follow-ups run, since there is no app here to show it.
//! SEE-ALSO: server/src/server/zmx_http.rs (`handle_renderer_command_http`, where it is used), packages/paths/src/settings_file.rs (the read and the durable save).

use std::path::PathBuf;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::paths::GxserverPaths;

const SETTINGS_FILE_NAME: &str = "native-sidebar-settings.json";
const MARKER_FILE_NAME: &str = "headless-settings.json";

fn settings_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_config_dir.join(SETTINGS_FILE_NAME)
}

fn marker_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join(MARKER_FILE_NAME)
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The hashes `headless-settings.json` vouches for: the file as gxserver last saved it, and the
/// one before it while that save is under way (`previous`, so a crash between writing the marker
/// and the settings file leaves a file gxserver still owns). `None` when there is no marker.
fn vouched_hashes(paths: &GxserverPaths) -> Option<Vec<String>> {
    let marker = std::fs::read(marker_path(paths)).ok()?;
    let marker = serde_json::from_slice::<Value>(&marker).ok()?;
    Some(
        ["sha256", "previous"]
            .iter()
            .filter_map(|key| marker[*key].as_str().map(str::to_string))
            .collect(),
    )
}

/// Whether the settings file is one no desktop app wrote: there is none, or it holds exactly what
/// gxserver last saved. `None` when the file could not be read.
fn gxserver_owns_settings(paths: &GxserverPaths) -> Option<bool> {
    let bytes = match std::fs::read(settings_path(paths)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(true),
        Err(_) => return None,
    };
    let hash = digest(&bytes);
    Some(vouched_hashes(paths).is_some_and(|hashes| hashes.contains(&hash)))
}

/// Why gxserver left a save to the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeftToTheApp {
    /// gxserver never saved this file: the desktop app did (or a person made it).
    AppsFile,
    /// gxserver saved it before, and something else changed it since: the app on its first start,
    /// Settings sync through the app, or a person editing it by hand.
    ChangedSince,
}

/// Why [`save_settings_patch`] answered `Ok(None)`, for a caller that words the refusal itself.
pub(crate) fn left_to_the_app(paths: &GxserverPaths) -> LeftToTheApp {
    if vouched_hashes(paths).is_some() {
        LeftToTheApp::ChangedSince
    } else {
        LeftToTheApp::AppsFile
    }
}

/// The settings file gxserver and the app read and write.
pub(crate) fn settings_file_path(paths: &GxserverPaths) -> PathBuf {
    settings_path(paths)
}

/// One save at a time: each reads the file, changes it and writes it back with its hash, so two
/// at once would drop one's change or leave a hash that is not the file's.
static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Saves the sign-ins choice and the outside-chats switch that settings sync or the phone brought
/// while no desktop app is open to take them (settings_sync/engine.rs `GXSERVER_APPLIES`): as any
/// headless save where gxserver owns the file, else held in gxserver's own state until the app's
/// file says them (held_settings.rs), never written into the app's file.
///
/// CDXC:AgentDataAccess 2026-11-29 WHY: the app is the one writer of its settings file
/// (CDXC:Settings 2026-11-07 above), but these two decide what gxserver itself reads, so a
/// computer whose app is closed must not keep reading the sign-ins after Don't allow elsewhere.
pub(crate) fn save_synced_data_access(
    paths: &GxserverPaths,
    patch: &Map<String, Value>,
) -> Result<Value, String> {
    if let Some(saved) = save_settings_patch(paths, patch)? {
        return Ok(saved);
    }
    crate::held_settings::hold(paths, patch)?;
    Ok(json!({
        "ok": true,
        "savedBy": "gxserver",
        "held": true,
        "keys": patch.keys().collect::<Vec<_>>(),
    }))
}

/// Adds or updates an Easy Connect remote machine directly in `native-sidebar-settings.json`
/// when no desktop renderer is attached (CDXC:RemotePairing 2026-12-17 DECISION, W593 Q1836).
/// Uses the same locked durable settings file writer (`ghostex_paths::settings_file`) and exact
/// `remoteMachines` entry schema as `apps/desktop/src/app/remote_conn/easy_connect_machines.rs`,
/// so headless servers and computers with the desktop app closed complete linking cleanly.
pub(crate) fn save_remote_machine_headlessly(
    paths: &GxserverPaths,
    machine: &Map<String, Value>,
) -> Result<String, String> {
    let name = machine
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing remote machine name.".to_string())?
        .to_string();
    let address = machine
        .get("easyConnectAddress")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing Easy Connect address.".to_string())?
        .to_string();
    let ssh_user = machine
        .get("sshUser")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let ssh_port = machine
        .get("sshPort")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .unwrap_or(22);

    let _one_at_a_time = SAVING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = settings_path(paths);
    let marker = marker_path(paths);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("Could not create {}: {error}", folder.display()))?;
    }
    let ((id, owned_before, new_hash), _problems) =
        ghostex_paths::settings_file::update(&path, |read| {
            let previous = (!read.bytes.is_empty()).then(|| digest(&read.bytes));
            let owned_before = match &previous {
                None => true,
                Some(hash) => vouched_hashes(paths).is_some_and(|hashes| hashes.contains(hash)),
            };
            let mut settings = read.object.unwrap_or_default();
            let mut machines = settings
                .get("remoteMachines")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let existing = machines.iter().position(|candidate| {
                candidate.get("transport").and_then(Value::as_str) == Some("easyConnect")
                    && candidate.get("easyConnectAddress").and_then(Value::as_str)
                        == Some(address.as_str())
            });
            let id = match existing {
                Some(index) => {
                    let entry = &mut machines[index];
                    entry["name"] = json!(name);
                    entry["sshUser"] = json!(ssh_user);
                    entry["sshPort"] = json!(ssh_port);
                    entry["disabled"] = json!(false);
                    entry
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .unwrap_or_default()
                        .to_string()
                }
                None => {
                    let id = format!(
                        "remote-{}",
                        &uuid::Uuid::new_v4().simple().to_string()[..12]
                    );
                    machines.push(json!({
                        "id": id,
                        "name": name,
                        "transport": "easyConnect",
                        "easyConnectAddress": address,
                        "sshHost": "",
                        "sshUser": ssh_user,
                        "sshPort": ssh_port,
                    }));
                    id
                }
            };
            settings.insert("remoteMachines".to_string(), Value::Array(machines));
            let bytes = serde_json::to_vec_pretty(&Value::Object(settings)).map_err(|error| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Could not encode the settings: {error}"),
                )
            })?;
            let new_hash = digest(&bytes);
            if owned_before {
                ghostex_paths::durable_file::write_durably(
                    &marker,
                    json!({ "sha256": new_hash, "previous": previous })
                        .to_string()
                        .as_bytes(),
                )?;
            }
            Ok(((id, owned_before, new_hash), bytes))
        })
        .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
    if owned_before {
        let _ = ghostex_paths::durable_file::write_durably(
            &marker,
            json!({ "sha256": new_hash }).to_string().as_bytes(),
        );
    }
    Ok(id)
}

/// Saves an `updateSettingsPatch` patch when gxserver owns the settings file here (a `null`
/// value removes the key). `Ok(None)` when it does not, so the caller answers as before.
pub(crate) fn save_settings_patch(
    paths: &GxserverPaths,
    patch: &Map<String, Value>,
) -> Result<Option<Value>, String> {
    let _one_at_a_time = SAVING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if gxserver_owns_settings(paths) != Some(true) {
        return Ok(None);
    }
    let path = settings_path(paths);
    let previous = std::fs::read(&path).ok().map(|bytes| digest(&bytes));
    let read = ghostex_paths::settings_file::read(&path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let mut settings = read.object.unwrap_or_default();
    // Saved with the experimental switches in place of Enable Experimental Features, so the old
    // key never overrides a switch saved here (CDXC:Extensions 2026-11-09 in the settings catalog).
    ghostex_settings_catalog::migrate_experimental_features_switch(&mut settings);
    ghostex_settings_catalog::migrate_retired_chat_looks(&mut settings);
    // Marked handovers is Off, Coordinators only or Every session (CDXC:MarkedHandovers 2026-11-13).
    ghostex_settings_catalog::migrate_marked_handovers(&mut settings);
    // Named from Agent approvals when it has no level yet (CDXC:Permissions 2026-12-06).
    ghostex_settings_catalog::permission_level::migrate_permission_level(&mut settings);
    // Whoever is on a removed named preset moves to Default (CDXC:Theming 2026-11-28).
    ghostex_settings_catalog::migrate_removed_theme_presets(&mut settings);
    let before = settings.clone();
    for (key, value) in patch {
        if value.is_null() {
            settings.remove(key);
        } else {
            settings.insert(key.clone(), value.clone());
        }
    }
    // The agent of Ghostex's own prompts goes along with a new Default agent.
    ghostex_settings_catalog::default_agent::carry_prompt_agent(&before, &mut settings, None);
    let bytes = serde_json::to_vec_pretty(&Value::Object(settings))
        .map_err(|error| format!("Could not encode the settings: {error}"))?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("Could not create {}: {error}", folder.display()))?;
    }
    // The marker first, vouching for the file before and after this save, each write durable: a
    // crash at any point leaves a file the marker vouches for, so gxserver keeps saving here.
    let marker = marker_path(paths);
    let vouch = |hashes: Value| {
        ghostex_paths::durable_file::write_durably(&marker, hashes.to_string().as_bytes())
            .map_err(|error| format!("Could not save {}: {error}", marker.display()))
    };
    let new_hash = digest(&bytes);
    vouch(json!({ "sha256": new_hash, "previous": previous }))?;
    ghostex_paths::settings_file::save(&path, &bytes)
        .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
    vouch(json!({ "sha256": new_hash }))?;
    // If SQLite already holds a persisted `agents.settings.v1` row, keep its `agentAcceptAllEnabled`
    // in step with a headless write so a stale `false` there cannot override turning it on (or vice
    // versa) under `agents::resolve_global_accept_all_enabled`. When no row is persisted yet, leave
    // it absent so first-start desktop hydration still sees `isPersisted: false`.
    if let Some(value) = patch.get("agentAcceptAllEnabled") {
        let next = value.as_bool().unwrap_or(false);
        if let Ok(db) = crate::storage::open_gxserver_database(paths) {
            if matches!(
                crate::agents::read_agent_settings_metadata_value(&db),
                Ok(Some(_))
            ) {
                let mut update = Map::new();
                update.insert("agentAcceptAllEnabled".to_string(), Value::Bool(next));
                let _ = crate::agents::update_agent_settings(&db, &update);
            }
        }
    }
    Ok(Some(json!({
        "ok": true,
        "savedBy": "gxserver",
        "keys": patch.keys().collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> (tempfile::TempDir, GxserverPaths) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        (temp, paths)
    }

    fn patch(value: Value) -> Map<String, Value> {
        value.as_object().expect("object").clone()
    }

    fn saved(paths: &GxserverPaths) -> Value {
        serde_json::from_slice(&std::fs::read(settings_path(paths)).expect("settings"))
            .expect("json")
    }

    #[test]
    fn a_computer_no_app_ever_saved_settings_on_takes_gxservers_saves() {
        let (_temp, paths) = fresh();
        let result = save_settings_patch(&paths, &patch(json!({"autoSleepMinutes": 30})))
            .expect("save")
            .expect("saved");
        assert_eq!(result["savedBy"], "gxserver");
        assert_eq!(saved(&paths), json!({"autoSleepMinutes": 30}));
        // Its own file again: the next save adds to it, and null removes a key.
        save_settings_patch(
            &paths,
            &patch(json!({"useAgentHooks": true, "autoSleepMinutes": null})),
        )
        .expect("save")
        .expect("saved");
        assert_eq!(saved(&paths), json!({"useAgentHooks": true}));
        // The readers every setting goes through see it.
        assert_eq!(
            crate::shared_settings_file::read_shared_settings(&paths).expect("settings")
                ["useAgentHooks"],
            true
        );
    }

    #[test]
    fn a_settings_file_anything_else_wrote_is_left_to_the_app() {
        let (_temp, paths) = fresh();
        std::fs::create_dir_all(&paths.app_config_dir).expect("dir");
        // The desktop app's file: gxserver never wrote it.
        std::fs::write(settings_path(&paths), r#"{"theme":"dark"}"#).expect("write");
        assert_eq!(
            save_settings_patch(&paths, &patch(json!({"autoSleepMinutes": 30}))).expect("save"),
            None
        );
        assert_eq!(saved(&paths), json!({"theme": "dark"}));

        // gxserver's own file, which the app then saved over on its first start.
        let (_temp, paths) = fresh();
        save_settings_patch(&paths, &patch(json!({"autoSleepMinutes": 30})))
            .expect("save")
            .expect("saved");
        std::fs::write(
            settings_path(&paths),
            r#"{"autoSleepMinutes":30,"theme":"dark"}"#,
        )
        .expect("app save");
        assert_eq!(
            save_settings_patch(&paths, &patch(json!({"autoSleepMinutes": 45}))).expect("save"),
            None
        );
    }
}
