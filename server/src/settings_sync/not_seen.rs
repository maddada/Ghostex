//! Nothing starts following the main computer before the user has seen what that changes.
//!
//! CDXC:SettingsSync 2026-12-30 WHY:
//! Computers whose settings differ are never overwritten silently (decision 2026-12-28 in apps/desktop/src/app/window/settings_modal/tabs/sync/turn_on.rs). Each place that picks a main computer or turns a switch on shows what changes and asks; this is the check behind all of them, so a place that forgets to ask, an app from before the question or a settings file with a switch turned on starts nothing. A call says `seen` once the user has said yes to what it showed; without it, only what changes nothing goes through. It holds here, where the change is made, and never as one computer that doesn't follow while the others do: there are no exceptions for one computer (decision 2026-12-05 in gx-core settings_sync/mod.rs). A pick an older phone app sends with its entries is made there already, so it is followed as before, with a copy kept first and Go back (follow_main.rs).
//! SEE-ALSO: own_report.rs (`preview`, what changes), for_the_user.rs (who may do this at all).

use std::collections::BTreeMap;

use ghostex_gx_core::settings_sync::{
    removed_key, shared_switch_key, SyncCategory, PRIMARY_KEY, SYNC_CATEGORIES,
};
use serde_json::{json, Value};

use crate::domain::DomainStateError;

use super::engine::Engine;

/// What a call without `seen` is told. The app says the same when a switch in its file went back
/// off (apps/desktop/src/app/gx_store/settings_sync.rs).
pub(crate) const NOT_SEEN: &str =
    "Settings on your computers would change. Settings > Sync shows what changes before anything does.";

impl Engine<'_> {
    /// Refuses to turn on the switches in `keys`, or to use `main` as the main computer, while the
    /// user hasn't seen what that changes.
    pub(super) fn refuse_unseen(
        &mut self,
        seen: bool,
        keys: &[String],
        main: Option<&str>,
    ) -> Result<(), DomainStateError> {
        if seen {
            return Ok(());
        }
        let current = self.primary().map(|primary| primary.server_id);
        // One that is on already starts nothing.
        let off: Vec<String> = SYNC_CATEGORIES
            .iter()
            .filter(|category| !self.enabled(&format!("{}/", category.prefix)))
            .map(|category| category.setting_key.to_string())
            .filter(|key| keys.contains(key))
            .collect();
        let starts = match main {
            Some(main) => current.as_deref() != Some(main),
            None => current.is_some() && !off.is_empty(),
        };
        if !starts {
            return Ok(());
        }
        self.fresh_report = true;
        self.export()?;
        if self.needs_a_look(&off, main) {
            return Err(DomainStateError::bad_request(NOT_SEEN));
        }
        Ok(())
    }

    /// The main computer the user removed, when `server_id` is that one: added back, the others
    /// follow it again.
    pub(super) fn is_removed_main(&self, server_id: &str) -> bool {
        self.primary().is_none()
            && self
                .store
                .entries
                .get(PRIMARY_KEY)
                .and_then(|pick| pick.value.as_ref())
                .is_some_and(|pick| pick["serverId"] == json!(server_id))
            && self
                .store
                .entries
                .get(&removed_key(server_id))
                .is_some_and(|entry| entry.value.is_some())
    }

    /// Whether a setting on some computer would change, or that can't be told.
    fn needs_a_look(&self, keys: &[String], main: Option<&str>) -> bool {
        let another_main = main.is_some_and(|main| main != self.server_id);
        if self.other_computers().is_empty() && !another_main {
            return false;
        }
        let preview = self.preview(keys, main.map(str::to_string));
        let list = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
        preview["main"]["known"] != json!(true)
            || list(&preview, "categories").iter().any(|category| {
                category["merged"] == json!(true)
                    || list(category, "computers").iter().any(|computer| {
                        computer["known"] != json!(true) || !list(computer, "changes").is_empty()
                    })
            })
    }

    /// The settings file has switches on that were off for every computer at the last step
    /// (`before`), and no call turned them on: they go back off, and the app says so, unless
    /// nothing changes with them.
    pub(super) fn keep_unseen_switches_off(
        &mut self,
        before: &BTreeMap<String, Value>,
        current: &mut BTreeMap<String, Value>,
    ) {
        let on = |category: &&SyncCategory| {
            let key = shared_switch_key(category);
            category.available
                && current.get(&key) == Some(&Value::Bool(true))
                && before.get(&key) == Some(&Value::Bool(false))
                && !self.enabled(&format!("{}/", category.prefix))
        };
        let on: Vec<&SyncCategory> = SYNC_CATEGORIES.iter().filter(on).collect();
        for category in on {
            if !self.needs_a_look(&[category.setting_key.to_string()], None) {
                continue;
            }
            self.want_back(category.setting_key, Value::Bool(false));
            current.insert(shared_switch_key(category), Value::Bool(false));
            self.store.not_seen = true;
        }
    }

    /// What to tell this computer's app about it. Waits for an open app.
    pub(super) fn not_seen_to_tell(&mut self) -> Option<Value> {
        if !self.store.not_seen || !self.state.event_hub.has_open_app() {
            return None;
        }
        self.store.not_seen = false;
        Some(json!({
            "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
            "serverId": self.server_id.clone(),
            "type": "settingsSyncNote",
            "note": { "kind": "syncNotSeen" },
        }))
    }
}
