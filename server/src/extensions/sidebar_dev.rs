//! `ghostex extensions dev <folder>` for a sidebar extension: puts what was saved in the folder
//! into the installed copy, so its sidebar loads again right away.
//!
//! The reason it asks for an install first is on [`run`].

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::script::service::{folder_fingerprint, DEV_POLL};
use super::{read_manifest, ExtensionError, ExtensionKind, ExtensionManifest, ExtensionResult};
use crate::server::AppState;

/// Loads `folder` into the installed extension and again after every saved change.
///
/// CDXC:Extensions 2026-12-30 WHY:
/// A script extension's dev folder runs with every permission it declares (script/mod.rs). A sidebar's may not: its page reads projects and chats for as long as it is on, so it keeps what the user ticked in Settings > Extensions > Install from folder…, and has to be installed there first. Each save is an ordinary install without an approval (store.rs `check_install_approval`), which grants nothing new and refuses an added website or background process. The folder is also kept out of the script host's dev folders, whose `sync` starts each of them as a script.
pub(super) fn run(
    state: &AppState,
    manifest: &ExtensionManifest,
    folder: PathBuf,
) -> ExtensionResult<Value> {
    let registry = &state.extension_registry;
    let id = manifest.name.clone();
    if registry.sidebar_extension(&id).is_err() {
        return Err(ExtensionError::bad_request(format!(
            "Install {} once first: Settings > Extensions > Install from folder…, and tick what it may do. Then run this again.",
            manifest.title
        )));
    }
    load(state, &id, &folder)?;
    let already_watched = registry
        .set_dev_sidebar(&id, Some(folder.clone()))
        .is_some_and(|previous| previous == folder);
    if !already_watched {
        let (state, id, folder) = (state.clone(), id.clone(), folder.clone());
        std::thread::spawn(move || watch(&state, &id, &folder));
    }
    Ok(json!({
        "id": id,
        "title": manifest.title,
        "folder": folder.to_string_lossy(),
        "actions": [],
        "slots": [],
        "dev": true,
    }))
}

/// Installs the folder over the installed copy, with the permissions that one has.
fn load(state: &AppState, id: &str, folder: &Path) -> ExtensionResult<()> {
    let registry = &state.extension_registry;
    let manifest = read_manifest(folder, Some(id))?;
    if manifest.kind != Some(ExtensionKind::Sidebar) {
        return Err(ExtensionError::bad_request(format!(
            "{} isn't a sidebar extension anymore.",
            manifest.title
        )));
    }
    let installed = registry.reinstall_sidebar(id, folder)?;
    registry.start_sidebar_server(&installed.id, &installed.manifest, &installed.state);
    let (asks, may) = (&installed.manifest, &installed.state);
    let permissions = asks
        .permissions
        .iter()
        .filter(|permission| !may.granted_permissions.contains(permission))
        .map(|permission| permission.as_str());
    let websites = asks
        .allowed_hosts
        .iter()
        .filter(|website| !may.granted_hosts.contains(website))
        .map(String::as_str);
    let missing: Vec<&str> = permissions.chain(websites).collect();
    if !missing.is_empty() {
        registry.scripts().logs.push(
            id,
            "warn",
            &format!(
                "It asks for {} but may not use that yet. Install it again with Settings > Extensions > Install from folder… to tick it.",
                missing.join(", ")
            ),
        );
    }
    super::ext_api::publish_extensions_changed(state);
    Ok(())
}

fn watch(state: &AppState, id: &str, folder: &Path) {
    let registry = &state.extension_registry;
    let mut last = folder_fingerprint(folder);
    loop {
        std::thread::sleep(DEV_POLL);
        if registry.dev_sidebar(id).as_deref() != Some(folder) {
            return;
        }
        // Uninstalled in the meantime: a save must not bring it back.
        if registry.sidebar_extension(id).is_err() {
            registry.set_dev_sidebar(id, None);
            return;
        }
        let now = folder_fingerprint(folder);
        if now == last {
            continue;
        }
        last = now;
        let logs = &registry.scripts().logs;
        match load(state, id, folder) {
            Ok(()) => logs.push(id, "info", "Reloaded after a change."),
            Err(error) => logs.push(
                id,
                "error",
                &format!(
                    "The change didn't load, so the last good version stays: {}",
                    error.message
                ),
            ),
        }
    }
}
