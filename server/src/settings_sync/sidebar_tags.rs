//! The custom Session Tags as Sidebar organization keys (the `spaces` category): one key per tag
//! and one for their order, so two computers' tags add up instead of one catalog replacing the
//! other.
//!
//! Keys: `spaces/sessionTag/<tagId>` (the tag's name, colour and icon; deleted with the tag) and
//! `spaces/sessionTagOrder` (the ids in order). The Session Tags list in Settings, which places
//! these tags among the built-in ones, syncs as the `sidebarSessionTagListItems` setting; its six
//! computed status entries are kept here through a write by an app that predates them
//! (`keep_status_entries_merged`, `keep_status_entries_exported`).
//!
//! CDXC:SettingsSync 2026-11-12 WHY:
//! A tag id is random (`custom-<token>`), so the tags two computers made apart never share a key and both survive their first sync; a whole-catalog value would have let the older catalog's tags vanish, and with them the tag on every session that carried one. A tag deleted on one computer is deleted on the others, as the Session Tags editor does on one computer. Supersedes "a remote daemon's tags stay that daemon's own" (CDXC:Sessions 2026-09-11 in custom_session_tags.rs) while Sidebar organization sync is on.

use std::collections::BTreeMap;

use ghostex_gx_core::settings_sync::setting_sync_key;
use ghostex_gx_core::{keep_status_entries, without_status_entries};
use serde_json::{json, Map, Value};

use crate::custom_session_tags::{read_custom_session_tags, write_custom_session_tags_and_publish};
use crate::domain::{DomainRepository, DomainStateError};

use super::engine::Engine;

const TAG_KEY_PREFIX: &str = "spaces/sessionTag/";
const TAG_ORDER_KEY: &str = "spaces/sessionTagOrder";
/// The Session Tags list setting, which holds the status entries.
const TAG_LIST_SETTING: &str = "sidebarSessionTagListItems";

/// The synced key of the Session Tags list.
pub(super) fn tag_list_key() -> String {
    setting_sync_key("spaces", TAG_LIST_SETTING)
}

/// A Session Tags key (rather than a Space, a group, a project's place or a setting).
pub(super) fn is_session_tag_key(key: &str) -> bool {
    key == TAG_ORDER_KEY || key.starts_with(TAG_KEY_PREFIX)
}

impl Engine<'_> {
    /// This computer's custom tags, by synced key.
    pub(super) fn session_tag_values(&self) -> Result<BTreeMap<String, Value>, DomainStateError> {
        let catalog = read_custom_session_tags(self.db)?;
        let mut values = BTreeMap::new();
        if let Some(tags) = catalog.get("tags").and_then(Value::as_object) {
            for (id, tag) in tags {
                values.insert(format!("{TAG_KEY_PREFIX}{id}"), tag.clone());
            }
        }
        if let Some(order) = catalog
            .get("order")
            .filter(|order| order.as_array().is_some_and(|order| !order.is_empty()))
        {
            values.insert(TAG_ORDER_KEY.to_string(), order.clone());
        }
        Ok(values)
    }

    /// Makes this computer's tags say what `wanted` (key and value, `None` deletes) says.
    pub(super) fn write_session_tags(
        &self,
        wanted: &[(String, Option<Value>, String)],
    ) -> Result<(), DomainStateError> {
        let wanted: Vec<&(String, Option<Value>, String)> = wanted
            .iter()
            .filter(|(key, _, _)| is_session_tag_key(key))
            .collect();
        if wanted.is_empty() {
            return Ok(());
        }
        let catalog = read_custom_session_tags(self.db)?;
        let mut tags: Map<String, Value> = catalog
            .get("tags")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut order: Vec<String> = catalog
            .get("order")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        for (key, value, _) in wanted {
            if key == TAG_ORDER_KEY {
                if let Some(synced) = value.as_ref().and_then(Value::as_array) {
                    order = synced
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                }
            } else if let Some(id) = key.strip_prefix(TAG_KEY_PREFIX) {
                match value {
                    Some(tag) => {
                        tags.insert(id.to_string(), tag.clone());
                    }
                    None => {
                        tags.remove(id);
                    }
                }
            }
        }
        // The synced order, then any tag it doesn't name yet (one made elsewhere a moment ago).
        let mut seen = std::collections::BTreeSet::new();
        order.retain(|id| tags.contains_key(id) && seen.insert(id.clone()));
        for id in tags.keys() {
            if !order.contains(id) {
                order.push(id.clone());
            }
        }
        let params =
            Map::from_iter([("state".to_string(), json!({ "order": order, "tags": tags }))]);
        let repository = DomainRepository::new(self.db, &self.server_id);
        write_custom_session_tags_and_publish(self.state, self.db, &repository, &params)?;
        Ok(())
    }

    /// After a merge in which another computer's write of the Session Tags list won: when it lacks
    /// status entries the list held here before (`previous`), puts them back where they were, as a
    /// new edit made here, so the repaired list wins everywhere and replaying the stripped write
    /// changes nothing (its stamp is older now).
    ///
    /// CDXC:SettingsSync 2026-11-14 WHY: an older phone or desktop drops the status entries from the list it writes back after a tag switch (gx-core sidebar_view/status_tags.rs `keep_status_entries`). The repair is an ordinary newer edit with this computer as its writer, not a rewrite under the incoming stamp, so newest-write-wins, conflict notes and Undo work as for every other key.
    pub(super) fn keep_status_entries_merged(&mut self, previous: Option<Value>) {
        let key = tag_list_key();
        let Some(previous) = previous else {
            return;
        };
        let Some(won) = self
            .store
            .entries
            .get(&key)
            .and_then(|entry| entry.value.clone())
        else {
            return;
        };
        if let Some(repaired) = keep_status_entries(&previous, &won) {
            self.edit(&key, Some(repaired));
        }
    }

    /// Before this computer's own values are taken into the entries: a Session Tags list saved here
    /// since the last step that lacks status entries the synced list holds goes in as an edit with
    /// them put back where the synced list has them, and the app saves the repaired list (an older
    /// desktop app saved it). Returns whether it took the list in, so the caller leaves the key
    /// alone. A list still at its default whose only difference from the last step is the status
    /// entries the default gained is no edit made here.
    ///
    /// CDXC:SettingsSync 2026-12-01 WHY: the baseline keeps the list as saved here, not the repaired one. With the repaired list as the baseline, the export a merge's import runs again in the same step (and every step until the app saved the repair) found the unrepaired file differing from it and repaired it again as a newer edit, so a newer tag edit another computer made in that sync was overwritten by this computer's older tags (review of #760, point 4). Now the file's list is an edit made here only once per change.
    pub(super) fn keep_status_entries_exported(
        &mut self,
        current: &BTreeMap<String, Value>,
    ) -> bool {
        let key = tag_list_key();
        let Some(value) = current.get(&key).cloned() else {
            return false;
        };
        let saved_here = self
            .settings()
            .and_then(|settings| settings.get(TAG_LIST_SETTING))
            .is_some();
        let Some(baseline) = self.store.value_baselines.get_mut("spaces") else {
            return false;
        };
        let before = baseline.get(&key);
        if before == Some(&value) {
            return false;
        }
        // CDXC:SettingsSync 2026-11-14 WHY: the shipped default of the list starts with the status entries now, so on a computer that never saved the list the update alone changed what it reads; taking that in as an edit would replace a list another computer arranged while this one's app was closed.
        if !saved_here
            && before.is_some_and(|before| {
                without_status_entries(before) == without_status_entries(&value)
            })
        {
            baseline.insert(key, value);
            return false;
        }
        let synced = self
            .store
            .entries
            .get(&key)
            .and_then(|entry| entry.value.clone());
        let Some(repaired) = synced.and_then(|synced| keep_status_entries(&synced, &value)) else {
            return false;
        };
        self.settings_patch
            .insert(TAG_LIST_SETTING.to_string(), repaired.clone());
        self.edit(&key, Some(repaired));
        true
    }
}
