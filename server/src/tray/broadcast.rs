//! Broadcast mode in the tray and menu bar menu: its switch, its icon, and session titles and
//! project names masked while it is on.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY: the plan puts the switch in the tray or menu bar menu too, changes the tray icon while it is on, and masks what the menu lists (session titles and project names an agent or a shell wrote can hold a host, a path or a key). The menu is drawn by the tray helper from this status, so gxserver masks the words before handing them over, with the one detector (gx-chat-core `screen_mask`). Computer names stay (OrcDev: "Hide the user name and home folder; computer names stay").
//! SEE-ALSO: apps/tray-helper/src/model.rs (the menu row and the icon), apps/desktop/src/app/screenshot_mode.rs (the switch).

use ghostex_gx_chat_core::screen_mask::{mask_text, set_known_values, KnownValue};
use serde_json::Value;

/// Whether Broadcast mode is on, read fresh from the shared settings file.
pub(super) fn broadcast_on() -> bool {
    crate::session_chat_notice::screenshot_mode_on()
}

/// `text` as the menu may show it while Broadcast mode is on (after [`register_known_values`]).
pub(super) fn masked(text: &str) -> String {
    mask_text(text).into_owned()
}

/// Registers the private values gxserver knows besides the ones the detector finds by their shape
/// (emails, keys, addresses): this computer's home folder and user name, the saved computers' SSH
/// hosts, users and Easy Connect addresses, and the saved accounts' emails and personal names, as
/// the desktop app does (apps/desktop/src/app/broadcast_known_values.rs). While Broadcast mode is
/// on, called each time the menu's sessions are read again, and each time the Live Activity worker
/// reads the sessions, once for all phones and also without the menu (live_activity/runtime.rs);
/// the registry ignores an unchanged list.
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: the tray first registered only the home folder and user
/// name, once, so a saved computer's host or an account name in a session title stayed readable in
/// the menu (tenth review). A computer's display name is never registered (OrcDev: "computer names
/// stay").
pub(crate) fn register_known_values(
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
) {
    let mut values = this_computer();
    let mut texts: Vec<String> = Vec::new();
    if let Some(settings) = crate::shared_settings_file::read_shared_settings(paths) {
        for machine in settings
            .get("remoteMachines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for field in ["sshHost", "sshUser", "easyConnectAddress"] {
                if let Some(text) = machine.get(field).and_then(Value::as_str) {
                    texts.push(text.to_string());
                }
            }
        }
    }
    if let Ok(registry) = crate::accounts::store::read(db) {
        for account in &registry.accounts {
            if account.identity.contains('@') {
                texts.push(account.identity.clone());
            }
            if let Some(synced) = &account.synced {
                texts.push(synced.email.clone());
            }
            // An account named after its agent ("Claude") is not private and would mask the word
            // everywhere: only names with a digit, `@` or `.`, or of two words or more.
            let name = account.name.trim();
            if name.contains('@')
                || name.contains('.')
                || name.chars().any(|c| c.is_ascii_digit())
                || name.split_whitespace().count() >= 2
            {
                texts.push(name.to_string());
            }
        }
    }
    values.extend(
        texts
            .iter()
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .map(KnownValue::value),
    );
    set_known_values(values);
}

/// This computer's home folder and user name.
fn this_computer() -> Vec<KnownValue> {
    let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| {
            home.to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string()
        })
        .filter(|home| home.len() > 1)
    else {
        return Vec::new();
    };
    let user = home
        .rsplit(['/', '\\'])
        .next()
        .map(str::to_string)
        .filter(|user| user.chars().count() >= 3);
    std::iter::once(KnownValue::home_folder(home))
        .chain(user.map(KnownValue::value))
        .collect()
}
