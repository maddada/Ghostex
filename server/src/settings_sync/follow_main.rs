//! Setting things once on the main computer: new installs start with every Sync switch on,
//! existing installs get a one-time offer to turn them all on, and a computer that starts
//! following the main computer keeps a copy of the values it replaced, which Settings > Sync can
//! put back.
//!
//! CDXC:SettingsSync 2026-12-19 DECISION:
//! User (Live page Q1965, Q1966, after "we want to encourage stuff being set once on main machine basically and all other machines just get settings"): every Sync switch starts on for a new install; an existing install keeps its switches and gets one card offering to turn them all on; a computer that starts following the main computer takes its values and keeps a backup of its own, with a way to restore it. Supersedes "only Spaces (and Boosts) on by default" (2026-12-05, 2026-12-12 in gx-core settings_sync/mod.rs) for new installs only. A new install is one whose gxserver never saved settings sync state. Since 2026-12-24 (Q2693, apps/mobile/app/src/settingsSync/settingsSync.ts) a new install paired with a phone takes the main computer's settings through that phone only after a yes there.
//! SEE-ALSO: packages/gx-core/src/settings_sync/mod.rs (SYNC_CATEGORIES), apps/desktop/src/app/window/settings_modal/tabs/sync.rs (the card and Restore), apps/mobile/app/src/settingsSync/primary.ts.

use ghostex_gx_core::settings_sync::SYNC_CATEGORIES;
use serde_json::{Map, Value};

use super::engine::{now_ms, Engine};
use super::store::FollowBackup;

impl Engine<'_> {
    /// On the first step a gxserver with these rules runs: a new install starts every Sync switch
    /// on, an existing one gets the offer. Then, on a new install, a switch never set reads as on.
    pub(super) fn decide_starting_switches(&mut self, existed: bool) {
        if !self.store.defaults_decided {
            self.store.defaults_decided = true;
            self.store.all_on_by_default = !existed;
            self.store.offer_all_on = existed;
        }
        if self.store.all_on_by_default {
            self.switch_on_unset(false);
        }
    }

    /// Turns on every Sync switch this computer never set (`all`: every switch, set or not), in
    /// this step's view of the settings file and in the patch the app saves.
    pub(super) fn switch_on_unset(&mut self, all: bool) {
        let mut settings = match self.settings.take() {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        for category in SYNC_CATEGORIES.iter().filter(|category| category.available) {
            if all || !settings.contains_key(category.setting_key) {
                if settings.get(category.setting_key) != Some(&Value::Bool(true)) {
                    self.settings_patch
                        .insert(category.setting_key.to_string(), Value::Bool(true));
                }
                settings.insert(category.setting_key.to_string(), Value::Bool(true));
            }
        }
        self.settings = Some(Value::Object(settings));
    }

    /// The answer to the "Set things once" card: `accept` turns every Sync switch on.
    pub(super) fn answer_all_on_offer(&mut self, accept: bool) {
        self.store.offer_all_on = false;
        if accept {
            // Unset switches read as on from now, as on a new install, even before the app saves.
            self.store.all_on_by_default = true;
            self.switch_on_unset(true);
        }
    }

    /// Before values from the main computer replace this computer's own settings, keeps each one
    /// it had (the first time per pick of the main computer).
    pub(super) fn back_up_before_following(&mut self, patch: &Map<String, Value>) {
        let Some(primary) = self.primary() else {
            return;
        };
        if primary.server_id == self.server_id || patch.is_empty() {
            return;
        }
        let pick = self
            .store
            .entries
            .get(ghostex_gx_core::settings_sync::PRIMARY_KEY)
            .map(|entry| entry.hlc.clone())
            .unwrap_or_default();
        let current = self.settings.clone();
        let backup = match &mut self.store.follow_backup {
            Some(backup) if backup.pick == pick && backup.restored_at_ms.is_none() => backup,
            slot => slot.insert(FollowBackup {
                pick,
                main_name: primary.name.clone(),
                at_ms: now_ms(),
                values: Default::default(),
                restored_at_ms: None,
            }),
        };
        for key in patch.keys() {
            // Sync's own switches are the main computer's choice, not this computer's settings.
            if SYNC_CATEGORIES
                .iter()
                .any(|category| category.setting_key == key)
            {
                continue;
            }
            backup.values.entry(key.clone()).or_insert_with(|| {
                current
                    .as_ref()
                    .and_then(|settings| settings.get(key))
                    .cloned()
                    .unwrap_or(Value::Null)
            });
        }
    }

    /// Puts the backed-up values back: they are saved here like a Settings edit, so while this
    /// computer follows the main computer they reach it and the others too.
    pub(super) fn restore_follow_backup(&mut self) -> bool {
        let Some(backup) = self
            .store
            .follow_backup
            .as_mut()
            .filter(|backup| backup.restored_at_ms.is_none() && !backup.values.is_empty())
        else {
            return false;
        };
        for (key, value) in &backup.values {
            let value = if value.is_null() {
                ghostex_settings_catalog::default_value(key)
                    .map(|default| ghostex_settings_catalog::ToJson::to_json(default).to_value())
            } else {
                Some(value.clone())
            };
            if let Some(value) =
                value.filter(|value| ghostex_gx_core::settings_patch_value_allowed(key, value))
            {
                self.settings_patch.insert(key.clone(), value);
            }
        }
        backup.restored_at_ms = Some(now_ms());
        true
    }

    /// What Settings > Sync shows of the above.
    pub(super) fn follow_main_status(&self) -> Value {
        let backup = self
            .store
            .follow_backup
            .as_ref()
            .filter(|backup| !backup.values.is_empty() && backup.restored_at_ms.is_none());
        serde_json::json!({
            "offerAllOn": self.store.offer_all_on,
            "followBackup": backup.map(|backup| serde_json::json!({
                "mainName": backup.main_name,
                "atMs": backup.at_ms,
                "count": backup.values.len(),
            })),
        })
    }
}
