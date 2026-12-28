//! Setting things once on the main computer: new installs start with every Sync switch on,
//! existing installs get a one-time offer to turn them all on, and a computer that starts
//! following the main computer keeps a copy of the values it replaced, which Settings > Sync can
//! put back.
//!
//! CDXC:SettingsSync 2026-12-19 DECISION:
//! User (Live page Q1965, Q1966, after "we want to encourage stuff being set once on main machine basically and all other machines just get settings"): every Sync switch starts on for a new install; an existing install keeps its switches and gets one card offering to turn them all on; a computer that starts following the main computer takes its values and keeps a backup of its own, with a way to restore it. Supersedes "only Spaces (and Boosts) on by default" (2026-12-05, 2026-12-12 in gx-core settings_sync/mod.rs) for new installs only. A new install is one whose gxserver never saved settings sync state. Since 2026-12-24 (Q2693, apps/mobile/app/src/settingsSync/settingsSync.ts) a new install paired with a phone takes the main computer's settings through that phone only after a yes there.
//!
//! CDXC:SettingsSync 2026-12-28 WHY:
//! Go back puts this computer's own settings back and turns the switches that brought the others off, on every computer. Before, Restore saved them while this computer still followed the main one, so one click replaced the settings of the main and every other computer, which kept no copy of theirs. Turning off for one computer alone isn't offered: "no per-computer overrides" (2026-12-05 in gx-core settings_sync/mod.rs), and with a main computer picked its switches hold everywhere.
//! SEE-ALSO: packages/gx-core/src/settings_sync/mod.rs (SYNC_CATEGORIES), apps/desktop/src/app/window/settings_modal/tabs/sync.rs (the card and Restore), apps/mobile/app/src/settingsSync/primary.ts.

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_core::settings_sync::{
    category_setting_keys, is_seed_hlc, item_by_item, key_category, own_title, setting_change,
    shared_switch_key, SyncCategory, EVERYTHING_ELSE_CATEGORY, SYNC_CATEGORIES,
};
use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;

use super::engine::{now_ms, Engine};
use super::store::{FollowBackup, GoingBack};

impl Engine<'_> {
    /// On the first step a gxserver with these rules runs: a new install starts every Sync switch
    /// on, an existing one gets the offer. Then, on a new install, a switch never set reads as on.
    /// Everything else, which came later, is asked for by itself (own_report.rs).
    pub(super) fn decide_starting_switches(&mut self, existed: bool) {
        if !self.store.defaults_decided {
            self.store.defaults_decided = true;
            self.store.all_on_by_default = !existed;
            self.store.offer_all_on = existed;
            if !existed {
                self.store.everything_else_decided = true;
                self.store.everything_else_by_default = true;
            }
        }
        self.switch_on_unset(false);
    }

    /// Turns on every Sync switch this computer never set and that is on by default here (`all`:
    /// every switch, set or not), in this step's view of the settings file and in the patch the
    /// app saves.
    pub(super) fn switch_on_unset(&mut self, all: bool) {
        for category in SYNC_CATEGORIES.iter().filter(|category| category.available) {
            let by_default = if category.prefix == EVERYTHING_ELSE_CATEGORY {
                self.store.everything_else_by_default
            } else {
                self.store.all_on_by_default
            };
            let unset = self
                .settings()
                .is_none_or(|settings| settings.get(category.setting_key).is_none());
            if all || by_default && unset {
                self.set_own_switch(category, true);
            }
        }
    }

    /// Sets this computer's own switch, in this step's view of the settings file and in the patch.
    fn set_own_switch(&mut self, category: &SyncCategory, on: bool) {
        let mut settings = match self.settings.take() {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        if settings.get(category.setting_key) != Some(&Value::Bool(on)) {
            self.settings_patch
                .insert(category.setting_key.to_string(), Value::Bool(on));
        }
        settings.insert(category.setting_key.to_string(), Value::Bool(on));
        self.settings = Some(Value::Object(settings));
    }

    /// The answer to the "Set things once" card: `accept` turns every Sync switch on.
    pub(super) fn answer_all_on_offer(&mut self, accept: bool) -> Result<(), DomainStateError> {
        self.store.offer_all_on = false;
        if accept {
            // Unset switches read as on from now, as on a new install, even before the app saves.
            self.store.all_on_by_default = true;
            self.store.everything_else_by_default = true;
            self.store.everything_else_decided = true;
            if self.primary().is_none() {
                self.switch_on_unset(true);
                return Ok(());
            }
            let all: Vec<String> = SYNC_CATEGORIES
                .iter()
                .map(|category| category.setting_key.to_string())
                .collect();
            return self.turn_on(&all);
        }
        Ok(())
    }

    /// Turns the switches in `keys` on, here and (with a main computer) for every computer.
    pub(super) fn turn_on(&mut self, keys: &[String]) -> Result<(), DomainStateError> {
        self.export()?;
        let has_main = self.primary().is_some();
        for category in SYNC_CATEGORIES
            .iter()
            .filter(|category| category.available && keys.iter().any(|k| k == category.setting_key))
        {
            if category.prefix == EVERYTHING_ELSE_CATEGORY {
                self.store.everything_else_decided = true;
            }
            if has_main {
                // The shared switch only: the import asks the app to save this computer's own,
                // round after round until its file says so. Read as saved already, a file the app
                // hadn't written yet would look like the user turning it off again.
                self.edit(&shared_switch_key(category), Some(Value::Bool(true)));
            } else {
                self.set_own_switch(category, true);
            }
        }
        self.import()
    }

    /// Category `prefix` starts syncing here, with `current` in it: what an earlier time kept of it
    /// stays while this computer still has what the main computer put there (the switch was off
    /// and on again), and is dropped where the user has changed it since: that is their own now.
    pub(super) fn start_copy_over(&mut self, prefix: &str, current: &BTreeMap<String, Value>) {
        let Some(primary) = self.primary() else {
            return;
        };
        if primary.server_id == self.server_id
            || !SYNC_CATEGORIES
                .iter()
                .any(|category| category.prefix == prefix)
        {
            return;
        }
        let settings = category_setting_keys(prefix);
        let file = self.settings.clone();
        let copy = self.follow_copy(&primary.name);
        let applied = std::mem::take(&mut copy.applied);
        let still_there =
            |key: &str, now: Option<&Value>| applied.get(key).is_none_or(|put| *put == print(now));
        copy.values.retain(|key, _| {
            !settings.contains(&key.as_str())
                || still_there(key, file.as_ref().and_then(|file| file.get(key)))
        });
        copy.items
            .retain(|key, _| key_category(key) != prefix || still_there(key, current.get(key)));
        copy.applied = applied;
        copy.starting.insert(prefix.to_string());
    }

    /// The copy of this computer's own things being kept, a new one after it was put back or this
    /// computer was the main one.
    fn follow_copy(&mut self, main_name: &str) -> &mut FollowBackup {
        let pick = self
            .store
            .entries
            .get(ghostex_gx_core::settings_sync::PRIMARY_KEY)
            .map(|entry| entry.hlc.clone())
            .unwrap_or_default();
        // Another main computer picked meanwhile keeps the copy: it is from before any of them.
        match &mut self.store.follow_backup {
            Some(copy) if copy.restored_at_ms.is_none() && !copy.closed => {
                copy.pick = pick;
                copy.main_name = main_name.to_string();
            }
            slot => {
                *slot = Some(FollowBackup {
                    pick,
                    main_name: main_name.to_string(),
                    at_ms: now_ms(),
                    ..FollowBackup::default()
                });
            }
        }
        self.store.follow_backup.get_or_insert_default()
    }

    /// Before the main computer's agents, skills, playbooks and the like replace this computer's
    /// (`wanted`, over `current`), keeps each one it had, the first time.
    pub(super) fn keep_items_before_following(
        &mut self,
        prefix: &str,
        wanted: &[(String, Option<Value>, String)],
        current: &BTreeMap<String, Value>,
    ) -> Result<(), DomainStateError> {
        let Some(primary) = self.primary() else {
            return Ok(());
        };
        if primary.server_id == self.server_id
            || prefix == "spaces"
            || !SYNC_CATEGORIES
                .iter()
                .any(|category| category.prefix == prefix)
        {
            return Ok(());
        }
        let items: Vec<(&String, Option<&Value>, Option<&Value>)> = wanted
            .iter()
            .filter(|(key, _, _)| {
                ghostex_gx_core::settings_sync::setting_of_sync_key(key).is_none()
            })
            .map(|(key, value, _)| (key, value.as_ref(), current.get(key)))
            .collect();
        if items.is_empty() {
            return Ok(());
        }
        let copy = self.follow_copy(&primary.name);
        let mut replaced = 0;
        for (key, value, own) in items {
            if own.is_some() && copy.starting.contains(prefix) {
                replaced += 1;
            }
            copy.applied.insert(key.clone(), print(value));
            if !copy.items.contains_key(key) {
                copy.items
                    .insert(key.clone(), own.cloned().unwrap_or(Value::Null));
            }
        }
        self.store.untold += replaced;
        // Kept before they are written over: a step that fails halfway saves nothing at its end.
        self.store.save(self.db)
    }

    /// Before values from the main computer replace this computer's own settings, keeps each one
    /// it had, the first time.
    pub(super) fn back_up_before_following(&mut self, patch: &Map<String, Value>) {
        let Some(primary) = self.primary() else {
            return;
        };
        if primary.server_id == self.server_id {
            return;
        }
        if !patch.is_empty() {
            let current = self.settings.clone();
            let always = category_setting_keys(ghostex_gx_core::settings_sync::ALWAYS_CATEGORY);
            let copy = self.follow_copy(&primary.name);
            let starting: BTreeSet<&str> = copy
                .starting
                .iter()
                .flat_map(|prefix| category_setting_keys(prefix))
                .collect();
            let mut replaced = 0;
            for key in patch.keys() {
                // Sync's own switches are the main computer's choice, not this computer's
                // settings, and what always syncs doesn't follow it.
                if always.contains(&key.as_str())
                    || SYNC_CATEGORIES
                        .iter()
                        .any(|category| category.setting_key == key)
                {
                    continue;
                }
                if starting.contains(key.as_str()) {
                    replaced += 1;
                }
                copy.applied.insert(key.clone(), print(patch.get(key)));
                if copy.values.contains_key(key) {
                    continue;
                }
                let own = current
                    .as_ref()
                    .and_then(|settings| settings.get(key))
                    .cloned()
                    .unwrap_or(Value::Null);
                copy.values.insert(key.clone(), own);
            }
            self.store.untold += replaced;
        }
        // The main computer's own values of a category are here: it has started.
        let main_id = primary.server_id;
        let entries = &self.store.entries;
        if let Some(copy) = &mut self.store.follow_backup {
            copy.starting.retain(|prefix| {
                !entries.values().any(|entry| {
                    key_category(&entry.key) == prefix
                        && entry.origin == main_id
                        && !is_seed_hlc(&entry.hlc)
                })
            });
        }
    }

    /// What to tell this computer's app once the step is saved: it now uses the main computer's
    /// settings, and how many of its own that replaced. Waits for an open app.
    pub(super) fn what_to_tell(&mut self) -> Option<Value> {
        if self.store.untold == 0 || !self.state.event_hub.has_open_app() {
            return None;
        }
        let count = std::mem::take(&mut self.store.untold);
        let main = self.primary()?;
        Some(json!({
            "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
            "serverId": self.server_id.clone(),
            "type": "settingsSyncNote",
            "note": { "kind": "followsMainComputer", "mainName": main.name, "count": count },
        }))
    }

    /// Go back: turns off the switches that brought the main computer's settings, for every
    /// computer, and puts what this computer had back here only.
    pub(super) fn go_back(&mut self) -> Result<bool, DomainStateError> {
        // What was changed here since goes out first, as it would have a moment later.
        self.export()?;
        let Some(copy) = self
            .store
            .follow_backup
            .clone()
            .filter(|copy| copy.restored_at_ms.is_none())
            .filter(|copy| !copy.values.is_empty() || !copy.items.is_empty())
        else {
            return Ok(false);
        };
        for category in SYNC_CATEGORIES {
            let prefix = category.prefix;
            let settings = category_setting_keys(prefix);
            let kept = copy
                .values
                .keys()
                .any(|key| settings.contains(&key.as_str()))
                || copy.items.keys().any(|key| key_category(key) == prefix);
            if !kept {
                continue;
            }
            if !self.category_ready(prefix)? {
                return Err(DomainStateError::bad_request(
                    "Ghostex can't read everything it has to put back on this computer yet. Try again in a moment.",
                ));
            }
            if self.enabled(&format!("{prefix}/")) {
                if self.primary().is_some() {
                    self.edit(&shared_switch_key(category), Some(Value::Bool(false)));
                }
                self.want_back(category.setting_key, Value::Bool(false));
            }
            let wanted: Vec<(String, Option<Value>, String)> = copy
                .items
                .iter()
                .filter(|(key, _)| key_category(key) == prefix)
                // An agent or skill that came along stays: nothing here is deleted.
                .filter(|(key, own)| !own.is_null() || !item_by_item(key))
                .map(|(key, own)| {
                    let mut own = (!own.is_null()).then(|| own.clone());
                    // Without its own sections, the main computer's would stay.
                    if key == "coordinator/playbook/overrides" {
                        if let Some(Value::Object(own)) = &mut own {
                            own.entry("sectionOverrides").or_insert_with(|| json!({}));
                        }
                    }
                    (key.clone(), own, self.name.clone())
                })
                .collect();
            if !wanted.is_empty() {
                self.write_category(prefix, &wanted, &mut Map::new())?;
            }
            self.store.value_baselines.remove(prefix);
        }
        for (key, own) in &copy.values {
            let own = if own.is_null() {
                ghostex_settings_catalog::default_value(key)
                    .map(|default| ghostex_settings_catalog::ToJson::to_json(default).to_value())
            } else {
                Some(own.clone())
            };
            if let Some(own) =
                own.filter(|own| ghostex_gx_core::settings_patch_value_allowed(key, own))
            {
                self.want_back(key, own);
            }
        }
        if let Some(copy) = &mut self.store.follow_backup {
            copy.restored_at_ms = Some(now_ms());
        }
        self.store.untold = 0;
        Ok(true)
    }

    /// Asks the app to save `to`, again every round until the file says something else than now:
    /// a closed app saves nothing, and nothing else here remembers what was wanted.
    fn want_back(&mut self, key: &str, to: Value) {
        let was = self
            .settings()
            .and_then(|settings| settings.get(key))
            .cloned()
            .unwrap_or(Value::Null);
        if was == to {
            // The app may still be about to save what an earlier round handed it.
            self.settings_patch.insert(key.to_string(), to);
            return;
        }
        self.settings_patch.insert(key.to_string(), to.clone());
        self.see_as(key, to.clone());
        self.store
            .going_back
            .insert(key.to_string(), GoingBack { to, was });
    }

    fn see_as(&mut self, key: &str, value: Value) {
        let mut settings = match self.settings.take() {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        settings.insert(key.to_string(), value);
        self.settings = Some(Value::Object(settings));
    }

    /// At the start of a step: what Go back wants and the app hasn't saved yet counts as this
    /// computer's settings, and goes to the app again.
    pub(super) fn keep_going_back(&mut self) {
        let settings = self.settings.clone();
        self.store.going_back.retain(|key, wanted| {
            let now = settings
                .as_ref()
                .and_then(|settings| settings.get(key))
                .unwrap_or(&Value::Null);
            *now == wanted.was
        });
        for (key, wanted) in self.store.going_back.clone() {
            self.settings_patch.insert(key.clone(), wanted.to.clone());
            self.see_as(&key, wanted.to);
        }
    }

    /// What Settings > Sync shows of the above.
    pub(super) fn follow_main_status(&self) -> Value {
        let copy = self
            .store
            .follow_backup
            .as_ref()
            .filter(|copy| copy.restored_at_ms.is_none());
        let changes = copy
            .map(|copy| self.replaced_things(copy))
            .unwrap_or_default();
        json!({
            "offerAllOn": self.store.offer_all_on,
            "offerEverythingElse": self.offers_everything_else(),
            "followBackup": copy.filter(|_| !changes.is_empty()).map(|copy| json!({
                "mainName": copy.main_name,
                "atMs": copy.at_ms,
                "count": changes.len(),
                "changes": changes,
                "switches": SYNC_CATEGORIES
                    .iter()
                    .filter(|category| self.enabled(&format!("{}/", category.prefix)))
                    .filter(|category| {
                        let settings = category_setting_keys(category.prefix);
                        copy.values.keys().any(|key| settings.contains(&key.as_str()))
                            || copy.items.keys().any(|key| key_category(key) == category.prefix)
                    })
                    .map(|category| category.label)
                    .collect::<Vec<_>>(),
            })),
        })
    }

    /// What Go back would change here: each kept thing that is different now.
    fn replaced_things(&self, copy: &FollowBackup) -> Vec<Value> {
        let default = |key: &str| {
            ghostex_settings_catalog::default_value(key)
                .map(|default| ghostex_settings_catalog::ToJson::to_json(default).to_value())
        };
        let settings = copy.values.iter().filter_map(|(key, own)| {
            let own = (!own.is_null())
                .then(|| own.clone())
                .or_else(|| default(key));
            let now = self
                .settings()
                .and_then(|settings| settings.get(key))
                .cloned()
                .or_else(|| default(key));
            (own != now).then(|| {
                let (title, from, to) = setting_change(key, own.as_ref(), now.as_ref());
                json!({ "title": title, "from": from, "to": to })
            })
        });
        let items = copy
            .items
            .iter()
            .filter(|(key, own)| !own.is_null() || !item_by_item(key))
            .map(|(key, own)| {
                json!({
                    "title": own_title(key, Some(own)),
                    "from": if own.is_null() { "none" } else { "its own" },
                    "to": format!("from {}", copy.main_name),
                })
            });
        settings.chain(items).collect()
    }
}

/// A fingerprint of one value (`None`: nothing there). The app may save 5 where 5.0 came in.
fn print(value: Option<&Value>) -> String {
    use sha2::{Digest, Sha256};
    let text = match value {
        None => String::new(),
        Some(Value::Number(number)) => format!("{:?}", number.as_f64()),
        Some(value) => value.to_string(),
    };
    hex::encode(&Sha256::digest(text.as_bytes())[..8])
}
