//! Which settings a caller of gxserver's API may change: the catalog's `agentWritable` rule,
//! applied to every `updateSettingsPatch` that reaches the app through `/api/dispatchRendererCommand`.
//!
//! CDXC:Security 2026-11-08 WHY: the design review (GitHub #495, section 5) found that `ghostex settings set` refused Remote, Accounts and secret-like keys while `ghostex actions dispatch updateSettingsPatch` (or any raw call to `/api/dispatchRendererCommand`) sent them to the app anyway. The rule now lives here, where every API write passes; the app's own Settings window saves without this route and is not limited by it. Settings an agent may write but that loosen security still need the owner's approval, which is the approvals gate's part.
//! SEE-ALSO: packages/settings-catalog/src/help/mod.rs (`agent_writable`), server/src/ghostex_cli/settings.rs (the same rule in the CLI's own words).

use std::collections::HashSet;
use std::sync::OnceLock;

use serde_json::{Map, Value};

/// Keys the API may write although the catalog lists them as JSON or app-managed: the hotkey maps
/// `ghostex settings hotkeys` saves whole (ghostex_cli/settings_hotkeys.rs), theme roles, saved
/// themes, per-agent session mode (`agentSessionMode` for the "Use Native for new chats" checkbox
/// and phone announcement sheet), per-agent "Switch to Native" offer dismissals
/// (`nativeSwitchOfferDismissedAgents`, Q4767/Q4769/Q4770), the compact card's last pick
/// (`compactBeforeSendingChoice`), which the web build and the phone save, and the connectors that
/// start with every chat (`connectorsStartWithEveryChat`): a list of connector names, which allows
/// no more than the switch beside it already does.
fn api_writable_json_keys() -> [&'static str; 8] {
    [
        "hotkeys",
        ghostex_settings_catalog::TERMINAL_HOTKEYS_SETTING_KEY,
        // The theme roles `ghostex theme set` saves whole (server/src/theme/).
        ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING,
        // The saved themes `ghostex theme save` appends to (server/src/theme/).
        "savedThemes",
        crate::acp::SESSION_MODE_SETTING_KEY,
        crate::acp::NATIVE_SWITCH_OFFER_DISMISSED_KEY,
        "compactBeforeSendingChoice",
        crate::connectors::CONNECTORS_WITH_EVERY_CHAT_SETTING,
    ]
}

fn agent_writable_keys() -> &'static HashSet<String> {
    static KEYS: OnceLock<HashSet<String>> = OnceLock::new();
    KEYS.get_or_init(|| {
        ghostex_settings_catalog::help::catalog()
            .settings
            .into_iter()
            .filter(|entry| {
                ghostex_settings_catalog::help::api_may_write(&entry.key, entry.agent_writable)
            })
            .map(|entry| entry.key)
            .chain(api_writable_json_keys().into_iter().map(str::to_string))
            .collect()
    })
}

/// User-only settings that paired owner devices (this computer's apps and paired
/// Ghostex phones, `Principal::is_owner_device()`) may sync through
/// `updateSettingsPatch`, while agents (`Session`), Collab guests (`Guest`),
/// extensions (`Extension`), and remote peers (`Peer`) remain blocked.
/// `agentPagesOpenWithoutAsking` is the toast's Always on a paired phone (#762).
/// The sign-ins choice and Read chats from outside Ghostex are the phone's Accounts screen
/// (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs): only the user chooses or turns the
/// switch, never an agent.
const OWNER_DEVICE_ONLY_API_KEYS: &[&str] = &[
    "analyticsEnabled",
    ghostex_settings_catalog::help::AGENT_PAGES_OPEN_WITHOUT_ASKING_SETTING,
    "agentSignIns",
    "readChatsOutsideGhostex",
];

/// The keys of `patch` the API may not change, in the patch's order. "Trust project folders
/// automatically" may be turned off here but never on (packages/settings-catalog/src/folder_trust.rs),
/// and so may "Run a status line command" (`CHAT_STATUS_LINE_COMMAND_RUN_SETTING`) and "Claude in
/// Chrome" (`CLAUDE_IN_CHROME_SETTING`).
pub(crate) fn refused_keys(patch: &Map<String, Value>) -> Vec<String> {
    refused_keys_for_caller(patch, false, false)
}

/// Like [`refused_keys`], additionally permitting [`OWNER_DEVICE_ONLY_API_KEYS`] when
/// `caller_is_owner_device` is true (e.g. a paired Ghostex phone toggling Analytics in
/// Mobile Settings and syncing it via `dispatchRendererCommand` -> `updateSettingsPatch`), and
/// turning on "Never stop for approvals" when `caller_is_paired_phone` is true (the phone asks
/// for its Face ID or fingerprint first; packages/settings-catalog/src/never_stop.rs).
pub(crate) fn refused_keys_for_caller(
    patch: &Map<String, Value>,
    caller_is_owner_device: bool,
    caller_is_paired_phone: bool,
) -> Vec<String> {
    use ghostex_settings_catalog::folder_trust::{
        TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING, TRUST_PROJECT_FOLDERS_SETTING,
    };
    use ghostex_settings_catalog::never_stop::{
        api_write_turns_on_never_stop, NEVER_STOP_CONFIRMED_SETTING, NEVER_STOP_SETTING,
    };
    use ghostex_settings_catalog::permission_level::{api_write_raises_level, LEVEL_KEYS};
    let allowed = agent_writable_keys();
    // The permission level may be lowered from anywhere but raised only in Ghostex's Settings
    // window or by a paired phone, which shows Skip permissions' notice and asks for its Face ID
    // or fingerprint first (CDXC:Permissions 2026-12-06 in the settings catalog
    // `permission_level`). A level sets folder trust too, so the phone may turn that on with it.
    let phone_level_key = |key: &str| {
        caller_is_paired_phone
            && (LEVEL_KEYS.contains(&key)
                || key == TRUST_PROJECT_FOLDERS_SETTING
                || key == TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING)
    };
    // CDXC:Permissions 2026-12-29 WHY: Ask for everything clears the time folder trust was confirmed. That key is not
    // agent-writable, so its empty value got the whole request refused, and a phone added with SSH details or another
    // computer's Settings could not make this computer stricter. Only clearing passes; a time still needs a paired phone.
    let clears_trust_time = |key: &str, value: &Value| {
        key == TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING
            && value.as_str().is_some_and(|at| at.trim().is_empty())
    };
    let current = std::cell::OnceCell::new();
    let current = || {
        current.get_or_init(|| {
            crate::shared_settings_file::read_shared_settings(&crate::paths::get_gxserver_paths(
                None,
            ))
            .and_then(|settings| settings.as_object().cloned())
            .unwrap_or_default()
        })
    };
    patch
        .iter()
        .filter(|(key, value)| {
            let never_stop_key =
                key.as_str() == NEVER_STOP_SETTING || key.as_str() == NEVER_STOP_CONFIRMED_SETTING;
            let phone_level_key = phone_level_key(key);
            let key_allowed = allowed.contains(key.as_str())
                || (caller_is_owner_device && OWNER_DEVICE_ONLY_API_KEYS.contains(&key.as_str()))
                || never_stop_key
                || phone_level_key
                || clears_trust_time(key, value);
            // The legacy switch migrates to a confirmed Skip on a fresh headless
            // file. Treat it like the level, even when the caller holds a CLI token.
            !key_allowed
                || (!caller_is_paired_phone
                    && key.as_str()
                        == ghostex_settings_catalog::permission_level::ACCEPT_ALL_SETTING
                    && value.as_bool() != Some(false))
                || (!phone_level_key
                    && ghostex_settings_catalog::folder_trust::api_write_turns_on_folder_trust(
                        key, value,
                    ))
                || api_write_turns_on_never_stop(key, value, caller_is_paired_phone)
                || (!phone_level_key
                    && LEVEL_KEYS.contains(&key.as_str())
                    && api_write_raises_level(key, value, current()))
                || ghostex_settings_catalog::help::api_write_turns_on_status_line_command(
                    key, value,
                )
                || ghostex_settings_catalog::help::api_write_turns_on_claude_in_chrome(
                    key,
                    value,
                    current(),
                )
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// What the refusal calls a setting when the catalog's own words don't fit a sentence, with its
/// page: Remote machines, which the catalog lists only as app state (its About page), and the
/// analytics switch, whose catalog title is the whole sentence the Settings row shows (that title
/// stays as it is for the row, search and Help).
const EDITED_ON_PAGE: &[(&str, &str, &str)] = &[
    ("remoteMachines", "Remote machines", "Devices"),
    ("analyticsEnabled", "Usage analytics", "About"),
];

/// What a refused change of the read-out settings answers, on this route and on the voice settings
/// route (server/security_gates.rs): what was not done and where it is done, and nothing about who
/// asked, since a check knows a caller only by what the request carries.
pub(crate) const READ_OUT_NOT_CHANGED: &str = "What the voice agent reads out wasn't changed. Change it in Settings > Voice Agent, on this computer or your phone.";

/// Added to a refusal when the request carried more than what was refused: a refused request
/// saves none of it.
const NOTHING_SAVED: &str = "Nothing in this request was saved.";

/// `message`, and, when the refused request also carried something that would have been taken
/// (`carried_more`), that none of it was saved.
///
/// CDXC:Copy 2026-11-30 WHY: a refusal names only what was refused ("… wasn't changed"), and a request with a refused key saves nothing at all, so without this an allowed setting sent beside it reads as saved.
pub(crate) fn with_nothing_saved(message: &str, carried_more: bool) -> String {
    if carried_more {
        format!("{message} {NOTHING_SAVED}")
    } else {
        message.to_string()
    }
}

/// The Sync switches of `patch` that only the user turns on: while a main computer is set, one of
/// them changes settings on every computer (settings_sync/for_the_user.rs).
pub(crate) fn sync_switches_refused(
    state: &crate::server::AppState,
    patch: &Map<String, Value>,
    caller_is_user: bool,
) -> Vec<String> {
    if caller_is_user {
        return Vec::new();
    }
    crate::settings_sync::switches_turned_on(state, patch)
}

/// The refusal's words for a settings patch of `sent` keys of which `keys` were refused: what
/// wasn't changed and where the user changes it.
pub(crate) fn refusal_message(keys: &[String], sent: usize) -> String {
    with_nothing_saved(&refused_words(keys), sent > keys.len())
}

fn refused_words(keys: &[String]) -> String {
    let (sync, others): (Vec<String>, Vec<String>) = keys.iter().cloned().partition(|key| {
        ghostex_gx_core::settings_sync::SYNC_CATEGORIES
            .iter()
            .any(|category| category.setting_key == key)
    });
    if !sync.is_empty() {
        let refusal = crate::settings_sync::SWITCH_REFUSAL;
        return if others.is_empty() {
            refusal.to_string()
        } else {
            format!("{refusal} {}", refused_words(&others))
        };
    }
    if !keys.is_empty()
        && keys.iter().all(|key| {
            ghostex_settings_catalog::help::VOICE_READ_OUT_SETTINGS.contains(&key.as_str())
        })
    {
        return READ_OUT_NOT_CHANGED.to_string();
    }
    if keys.iter().any(|key| {
        key == ghostex_settings_catalog::permission_level::ACCEPT_ALL_SETTING
            || ghostex_settings_catalog::permission_level::LEVEL_KEYS.contains(&key.as_str())
    }) {
        return ghostex_settings_catalog::permission_level::RAISE_REFUSAL.to_string();
    }
    use ghostex_settings_catalog::folder_trust::{
        TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING, TRUST_PROJECT_FOLDERS_SETTING, TURN_ON_REFUSAL,
    };
    if keys.iter().any(|key| {
        key == TRUST_PROJECT_FOLDERS_SETTING || key == TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING
    }) {
        return TURN_ON_REFUSAL.to_string();
    }
    if keys
        .iter()
        .any(|key| key == ghostex_settings_catalog::help::CHAT_STATUS_LINE_COMMAND_RUN_SETTING)
    {
        return ghostex_settings_catalog::help::STATUS_LINE_COMMAND_TURN_ON_REFUSAL.to_string();
    }
    if keys
        .iter()
        .any(|key| key == ghostex_settings_catalog::help::CLAUDE_IN_CHROME_SETTING)
    {
        return ghostex_settings_catalog::help::CLAUDE_IN_CHROME_TURN_ON_REFUSAL.to_string();
    }
    use ghostex_settings_catalog::never_stop::{
        NEVER_STOP_CONFIRMED_SETTING, NEVER_STOP_SETTING, TURN_ON_REFUSAL as NEVER_STOP_REFUSAL,
    };
    if keys
        .iter()
        .any(|key| key == NEVER_STOP_SETTING || key == NEVER_STOP_CONFIRMED_SETTING)
    {
        return NEVER_STOP_REFUSAL.to_string();
    }
    let catalog = ghostex_settings_catalog::help::catalog();
    // Settings are named with their page; a key that is no setting (app state saved with the
    // settings, or a key Ghostex does not know) is told apart, since no Settings page changes it.
    let mut settings = Vec::new();
    let mut not_settings = Vec::new();
    for key in keys {
        if let Some((_, title, page)) = EDITED_ON_PAGE.iter().find(|(id, ..)| id == key) {
            settings.push(format!("\"{title}\" (Settings > {page})"));
            continue;
        }
        match catalog.settings.iter().find(|entry| &entry.key == key) {
            Some(entry)
                if entry.section != ghostex_settings_catalog::help::INTERNAL_STATE_SECTION =>
            {
                settings.push(format!(
                    "\"{}\" (Settings > {})",
                    entry.title, entry.tab_title
                ));
            }
            _ => not_settings.push(format!("\"{key}\"")),
        }
    }
    // What was not done and where it is done, and nothing about who asked ([`READ_OUT_NOT_CHANGED`]).
    let mut sentences = Vec::new();
    match settings.as_slice() {
        [] => {}
        [one] => sentences.push(format!(
            "{one} wasn't changed. Change it in Ghostex's Settings window."
        )),
        several => sentences.push(format!(
            "These settings weren't changed: {}. Change them in Ghostex's Settings window.",
            several.join(", ")
        )),
    }
    match not_settings.as_slice() {
        [] => {}
        [one] => sentences.push(format!(
            "{one} isn't a setting, so nothing was changed for it."
        )),
        several => sentences.push(format!(
            "These aren't settings, so nothing was changed for them: {}.",
            several.join(", ")
        )),
    }
    sentences.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_settings_catalog::folder_trust::{
        TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING, TRUST_PROJECT_FOLDERS_SETTING,
    };
    use serde_json::json;

    fn refused(key: &str, value: Value, paired_phone: bool) -> bool {
        let patch = Map::from_iter([(key.to_string(), value)]);
        !refused_keys_for_caller(&patch, true, paired_phone).is_empty()
    }

    #[test]
    fn folder_trust_is_cleared_from_anywhere_but_confirmed_only_by_a_paired_phone() {
        let time = TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING;
        assert!(!refused(time, json!(""), false));
        assert!(!refused(TRUST_PROJECT_FOLDERS_SETTING, json!(false), false));
        for value in [
            json!("2026-12-29T06:00:00Z"),
            json!(true),
            json!(1),
            Value::Null,
        ] {
            assert!(refused(time, value.clone(), false), "{value}");
        }
        assert!(refused(TRUST_PROJECT_FOLDERS_SETTING, json!(true), false));
        assert!(!refused(time, json!("2026-12-29T06:00:00Z"), true));
        assert!(!refused(TRUST_PROJECT_FOLDERS_SETTING, json!(true), true));
    }
}
