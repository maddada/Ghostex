//! The primary computer: one computer of the sync group whose settings the others and the phones
//! use. The choice itself is the `group/primary` key, so it reaches every computer and phone of the
//! group; while one is set, Settings > Sync's switches are shared too (`primary/setting/<switch>`),
//! so what follows the primary is the same everywhere.
//!
//! CDXC:SettingsSync 2026-12-05 DECISION:
//! User (Q486 to Q492, every recommended choice, and the note "when we set a primary it's set for all machines and the phone also"): the primary is picked in Settings > Sync and that pick holds for every computer and phone; the Sync switches set there decide what follows it everywhere; a followed setting changed on another computer changes it on the primary too; while the primary is offline the others keep what they got and may still change things, and when it is back its own change of the same setting meanwhile wins; computers and phones with an older Ghostex follow it through today's sync; the settings that belong to one computer (glass picture or video, scale and zoom, shortcuts between different systems) stay on each computer; without a primary, sync works exactly as before. Only a computer can be the primary, never a phone. Since 2026-12-19 (Q1968, apps/desktop/src/app/window/settings_modal/fields/primary_line.rs) a followed setting is read-only on the others while the main computer is offline. Since 2026-12-24 (Q2693, apps/mobile/app/src/settingsSync/settingsSync.ts) the pick reaches a computer paired with a phone from then on through that phone only after a yes to syncing with it.
//!
//! SEE-ALSO: server/src/settings_sync/primary.rs (taking over, the primary winning a conflict), apps/desktop/src/app/window/settings_modal/tabs/sync.rs and fields/row.rs (the menu and the "From <primary>" line), apps/mobile/app/src/settingsSync/primary.ts.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::entries::SyncEntry;
use super::{
    category_enabled, category_setting_keys, is_phone_member, member_key, removed_key,
    SyncCategory, SYNC_CATEGORIES,
};

/// The key that names the primary computer (`{"serverId": …, "name": …}`; a deletion means none).
pub const PRIMARY_KEY: &str = "group/primary";

/// The key prefix of the shared Sync switches, which sync only while a primary is set.
pub const PRIMARY_CATEGORY: &str = "primary";

/// The primary computer as the entries name it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Primary {
    pub server_id: String,
    pub name: String,
}

/// The value of [`PRIMARY_KEY`] that picks `server_id`.
pub fn primary_value(server_id: &str, name: &str) -> Value {
    json!({ "serverId": server_id, "name": name })
}

/// The primary computer the entries name, while it is still a computer of the group: one that was
/// removed, or a phone, is no primary.
pub fn primary_of(entries: &BTreeMap<String, SyncEntry>) -> Option<Primary> {
    let value = entries.get(PRIMARY_KEY)?.value.as_ref()?;
    let server_id = value.get("serverId")?.as_str()?.trim();
    if server_id.is_empty() || is_phone_member(server_id) {
        return None;
    }
    let removed = entries
        .get(&removed_key(server_id))
        .is_some_and(|entry| entry.value.is_some());
    if removed {
        return None;
    }
    let member_name = entries
        .get(&member_key(server_id))
        .and_then(|entry| entry.value.as_ref())
        .and_then(|member| member.get("name"))
        .and_then(Value::as_str);
    let name = member_name
        .or_else(|| value.get("name").and_then(Value::as_str))
        .unwrap_or(server_id);
    Some(Primary {
        server_id: server_id.to_string(),
        name: name.to_string(),
    })
}

/// The shared switch of `category` (`primary/setting/syncAppearance`).
pub fn shared_switch_key(category: &SyncCategory) -> String {
    format!("{PRIMARY_CATEGORY}/setting/{}", category.setting_key)
}

/// Whether a shared switch entry belongs to the current pick: written after `group/primary` was.
/// The primary writes every shared switch again when it takes over, so a switch older than the
/// pick is a previous primary's (or one written before any primary) and is not followed.
pub fn shared_switch_is_current(entries: &BTreeMap<String, SyncEntry>, entry: &SyncEntry) -> bool {
    entries
        .get(PRIMARY_KEY)
        .is_some_and(|pick| entry.hlc > pick.hlc)
}

/// The primary's switch for `category`, once the primary (or a computer after it) has written it
/// since the pick; `None` while no primary is set or it hasn't taken over yet (it is offline).
fn shared_switch(category: &SyncCategory, entries: &BTreeMap<String, SyncEntry>) -> Option<bool> {
    primary_of(entries)?;
    entries
        .get(&shared_switch_key(category))
        .filter(|entry| shared_switch_is_current(entries, entry))
        .and_then(|entry| entry.value.as_ref())
        .and_then(Value::as_bool)
}

/// Whether `category` syncs on a computer whose settings file holds `settings`: the primary's
/// switch once it has written one since the pick, else this computer's own switch.
pub fn category_follows(
    category: &SyncCategory,
    entries: &BTreeMap<String, SyncEntry>,
    settings: Option<&Value>,
) -> bool {
    if !category.available {
        return false;
    }
    // Everything else is the main computer's (CDXC:SettingsSync 2026-12-28 in
    // everything_else.rs): without one, two computers that meet would take each other's.
    if category.prefix == super::EVERYTHING_ELSE_CATEGORY && primary_of(entries).is_none() {
        return false;
    }
    shared_switch(category, entries).unwrap_or_else(|| category_enabled(category, settings))
}

/// The settings-file keys that follow the primary: every setting of a value category the primary
/// has on (the ones that belong to one computer are never among them, settings_keys.rs
/// `APPEARANCE_LEFT_OUT`). Empty without a primary, and until the primary has taken over.
/// Rows besides settings-file keys whose value comes with `prefix`, by their Settings row id.
///
/// CDXC:SettingsSync 2026-12-18 DECISION:
/// User (issue #1814, Live page Q1935): while Sync > Coordinator follows the main computer, the Coordinators page's Thread models and When usage runs low rows show the "From <main>" line other followed rows show. Their values are gxserver's coordinator setup (`coordinator/setup/defaults`), not settings-file keys, so they are named here by row id for that line only; value sync never reads this list.
fn followed_row_ids(prefix: &str) -> &'static [&'static str] {
    match prefix {
        "coordinator" => &[
            "coordinatorWork-large",
            "coordinatorWork-focused",
            "coordinatorWork-simple",
            "coordinatorLowUsage",
            "coordinatorLowUsageAgent",
            "coordinatorCarryOn",
        ],
        // Autopilot's shared settings (server settings_sync/autopilot_bridge.rs), named once so
        // its page can tell they follow the main computer.
        "autopilot" => &["autopilotShared"],
        _ => &[],
    }
}

pub fn followed_settings(entries: &BTreeMap<String, SyncEntry>) -> Vec<&'static str> {
    SYNC_CATEGORIES
        .iter()
        .filter(|category| category.available && shared_switch(category, entries) == Some(true))
        .flat_map(|category| {
            category_setting_keys(category.prefix)
                .into_iter()
                .chain(followed_row_ids(category.prefix).iter().copied())
        })
        .collect()
}
