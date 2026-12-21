//! The shape a `kind: "script"` manifest must have, checked on install, on `ghostex extensions dev`
//! and when the catalog is read.

use std::path::Path;

use super::super::{validate_relative_path, ExtensionError, ExtensionManifest, ExtensionResult};

/// The default slot height in points, and the range a slot may ask for.
pub(crate) const DEFAULT_SLOT_HEIGHT: u32 = 40;
pub(crate) const SLOT_HEIGHT_RANGE: std::ops::RangeInclusive<u32> = 24..=320;
/// The most a script's own files (`main` and what it requires) may weigh, each.
pub(crate) const MAX_SCRIPT_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn valid_contribution_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// `main` and `contributes` (at least one action or slot), and none of the other kinds' fields.
pub(crate) fn validate_script_shape(manifest: &ExtensionManifest) -> ExtensionResult<()> {
    if manifest.terminal.is_some()
        || manifest.server.is_some()
        || !manifest.placements.is_empty()
        || manifest.default_placement.is_some()
        || manifest.modal.is_some()
        || manifest.popup.is_some()
    {
        return Err(ExtensionError::bad_request(
            "A script extension cannot declare placements, defaultPlacement, server, terminal, modal or popup.",
        ));
    }
    let main = manifest.main.as_deref().ok_or_else(|| {
        ExtensionError::bad_request("A script extension needs main (its .js file).")
    })?;
    validate_relative_path(main, "main")?;
    let lower = main.to_ascii_lowercase();
    if !(lower.ends_with(".js") || lower.ends_with(".cjs")) {
        return Err(ExtensionError::bad_request(
            "A script extension's main must be a .js or .cjs file.",
        ));
    }
    let contributes = manifest.contributes.as_ref().ok_or_else(|| {
        ExtensionError::bad_request(
            "A script extension needs contributes (actions, slots or both).",
        )
    })?;
    if contributes.actions.is_empty() && contributes.slots.is_empty() {
        return Err(ExtensionError::bad_request(
            "contributes needs at least one action or slot.",
        ));
    }
    let mut ids = std::collections::BTreeSet::new();
    for action in &contributes.actions {
        if !valid_contribution_id(&action.id) || !ids.insert(("action", action.id.as_str())) {
            return Err(ExtensionError::bad_request(format!(
                "Action id {:?} must be 1-64 letters, digits, '.', '_' or '-', and different from the others.",
                action.id
            )));
        }
        if action.title.trim().is_empty() || action.title.chars().count() > 80 {
            return Err(ExtensionError::bad_request(format!(
                "Action {:?} needs a title of 1 to 80 characters.",
                action.id
            )));
        }
        if action
            .key
            .as_deref()
            .is_some_and(|key| key.trim().is_empty() || key.len() > 32)
        {
            return Err(ExtensionError::bad_request(format!(
                "Action {:?} has an invalid key.",
                action.id
            )));
        }
    }
    for slot in &contributes.slots {
        if !valid_contribution_id(&slot.id) || !ids.insert(("slot", slot.id.as_str())) {
            return Err(ExtensionError::bad_request(format!(
                "Slot id {:?} must be 1-64 letters, digits, '.', '_' or '-', and different from the others.",
                slot.id
            )));
        }
        if slot.title.trim().is_empty() || slot.title.chars().count() > 80 {
            return Err(ExtensionError::bad_request(format!(
                "Slot {:?} needs a title of 1 to 80 characters.",
                slot.id
            )));
        }
        if slot
            .height
            .is_some_and(|height| !SLOT_HEIGHT_RANGE.contains(&height))
        {
            return Err(ExtensionError::bad_request(format!(
                "Slot {:?} height must be 24 to 320.",
                slot.id
            )));
        }
    }
    Ok(())
}

/// The `main` file is in the folder.
pub(crate) fn validate_script_payload(
    manifest: &ExtensionManifest,
    payload_dir: &Path,
) -> ExtensionResult<()> {
    let main = manifest.main.as_deref().unwrap_or_default();
    let path = payload_dir.join(main);
    match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_SCRIPT_FILE_BYTES => Ok(()),
        Ok(_) => Err(ExtensionError::bad_request(format!(
            "Extension main {main} must be a file of at most {MAX_SCRIPT_FILE_BYTES} bytes."
        ))),
        Err(_) => Err(ExtensionError::bad_request(format!(
            "Extension main does not exist: {main}"
        ))),
    }
}
