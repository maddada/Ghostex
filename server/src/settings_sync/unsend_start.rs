//! Unsend between the user's computers: on until somebody chooses (packages/settings-catalog/src/unsend.rs).
//! For a while new installs started without it. That was nobody's choice: it is turned on there now,
//! and never turns it off on a computer whose user has it.

use std::collections::BTreeSet;

use ghostex_gx_core::settings_sync::{
    is_seed_hlc, seed_hlc, seed_hlc_since, setting_of_sync_key, setting_sync_key, SyncEntry,
    ALWAYS_CATEGORY,
};
use ghostex_settings_catalog::unsend::{self, ASKED_KEY, STARTED_OFF_KEY, SWITCH_KEY};
use serde_json::{json, Map, Value};

use super::engine::{now_ms, Engine};

/// "on" or "off": what Unsend is while no computer synced a choice (`always/setting/chatUnsend`);
/// "off" only from a computer on an older Ghostex. The phone reads it (apps/mobile/app/src/settingsSync/unsend.ts); not a setting, so an older
/// Ghostex passes it on and does nothing with it.
pub(super) const STARTED_KEY: &str = "always/unsendStarted";

/// The stamp of the "on" that stands for "nobody chose" in `always/setting/chatUnsend`. No computer's
/// name is in it, so every computer writes the same one, and it sorts before anything a computer
/// says about itself, a plain seed included.
fn nobodys_stamp() -> String {
    seed_hlc("")
}

/// Whether `entry` only says that nobody chose.
pub(super) fn is_nobodys_choice(entry: &SyncEntry) -> bool {
    entry.hlc == nobodys_stamp()
}

impl Engine<'_> {
    /// Turns Unsend on where an install started without it and nobody ever chose, and from then on
    /// treats this computer like any other: on, and asked after a few messages. A choice stays,
    /// also "off" by somebody who had turned it on before.
    ///
    /// CDXC:SessionChat 2026-12-30 WHY: only the entries know whether "off" is a choice, since the settings file looks the same for whoever turned Unsend on and off again. What was never chosen must not go out as an edit either: it would turn Unsend on again on the user's other computers where they switched it off. So the step reads the file as if it already said so, the two keys leave the baseline, and the file follows once the app (or gxserver, where it owns the file) saves it.
    pub(super) fn start_with_unsend(&mut self) {
        let switch = setting_sync_key(ALWAYS_CATEGORY, SWITCH_KEY);
        let asked = setting_sync_key(ALWAYS_CATEGORY, ASKED_KEY);
        let Some(settings) = self.settings.as_mut().and_then(Value::as_object_mut) else {
            return;
        };
        if !unsend::started_off(settings) {
            return;
        }
        let on = unsend::is_on(settings);
        let known = self.store.entries.get(&switch);
        let chosen = known
            .filter(|entry| !is_nobodys_choice(entry))
            .and_then(|entry| entry.value.clone());
        let mut patch = Map::from_iter([(STARTED_OFF_KEY.to_string(), json!(false))]);
        match chosen {
            // Sync brings the choice first; this comes once the file says it too.
            Some(value) if value != json!(on) => return,
            Some(_) => {}
            // Just turned on here: the export makes it a choice.
            None if on && known.is_none() => return,
            None => {
                patch.insert(SWITCH_KEY.to_string(), json!(true));
                patch.insert(ASKED_KEY.to_string(), json!(false));
                if let Some(baseline) = self.store.value_baselines.get_mut(ALWAYS_CATEGORY) {
                    baseline.remove(&switch);
                    baseline.remove(&asked);
                }
            }
        }
        for (key, value) in &patch {
            settings.insert(key.clone(), value.clone());
        }
        let app_open = self.state.event_hub.has_open_app();
        if !app_open
            && matches!(
                crate::headless_settings::save_settings_patch(&self.state.paths, &patch),
                Ok(Some(_))
            )
        {
            return;
        }
        self.settings_patch.extend(patch);
    }

    /// For what this computer seeds, which only its first sync and a setting new to its baseline
    /// do: what it saved at its first start counts as a default, and an answer already given counts
    /// as a choice.
    ///
    /// CDXC:SessionChat 2026-12-28 WHY: `chatUnsend` always syncs, and an existing user who never touched it has synced nothing. The off a new install saves would have filled that gap and turned Unsend off on all of their computers the day they added one. That holds after the first sync too: a computer that went back to a version without Unsend loses the two keys from its baseline, and seeds them again once it updates.
    pub(super) fn unsend_start_is_no_choice(&self, defaults: &mut BTreeSet<String>) {
        let Some(settings) = self.settings().and_then(Value::as_object) else {
            return;
        };
        let (switch, asked) = (
            setting_sync_key(ALWAYS_CATEGORY, SWITCH_KEY),
            setting_sync_key(ALWAYS_CATEGORY, ASKED_KEY),
        );
        if unsend::started_off(settings) {
            defaults.insert(asked);
            if unsend::is_on(settings) {
                defaults.remove(&switch);
            } else {
                defaults.insert(switch);
            }
        } else if settings.get(ASKED_KEY) == Some(&Value::Bool(true)) {
            defaults.remove(&switch);
        }
    }

    /// Whether this computer has nothing to say about `key` but how Unsend started here.
    pub(super) fn unsend_only_started_so(&self, key: &str) -> bool {
        let Some(settings) = self.settings().and_then(Value::as_object) else {
            return false;
        };
        unsend::started_off(settings)
            && match setting_of_sync_key(key) {
                Some(SWITCH_KEY) => !unsend::is_on(settings),
                Some(ASKED_KEY) => true,
                _ => false,
            }
    }

    /// After this computer's edits: "Keep" changes no setting, so the answer takes the switch
    /// along, and a computer that started without Unsend follows it.
    pub(super) fn unsend_follows_its_answer(&mut self) {
        let switch = setting_sync_key(ALWAYS_CATEGORY, SWITCH_KEY);
        let on = self
            .settings()
            .and_then(Value::as_object)
            .is_none_or(unsend::is_on);
        // The same "on", but chosen now.
        if self
            .store
            .entries
            .get(&switch)
            .is_some_and(is_nobodys_choice)
        {
            self.store.entries.remove(&switch);
        }
        self.edit(&switch, Some(Value::Bool(on)));
    }

    /// Says that Unsend is on while nobody chose, for a computer on an older Ghostex that started
    /// without it: that one keeps its "off" to itself, and takes this "on".
    pub(super) fn say_unsend_is_on(&mut self) {
        let switch = setting_sync_key(ALWAYS_CATEGORY, SWITCH_KEY);
        let on = self
            .settings()
            .and_then(Value::as_object)
            .is_none_or(unsend::is_on);
        if !on || self.store.entries.contains_key(&switch) {
            return;
        }
        self.store.entries.insert(
            switch.clone(),
            SyncEntry {
                key: switch,
                value: Some(json!(true)),
                hlc: nobodys_stamp(),
                parent: None,
                origin: self.server_id.clone(),
                origin_name: self.name.clone(),
            },
        );
    }

    /// Says how Unsend started here, for the phone. One computer that had it before is enough for
    /// "on": its seed wins over every new install's.
    pub(super) fn say_how_unsend_started(&mut self) {
        let off = self
            .settings()
            .and_then(Value::as_object)
            .is_some_and(unsend::started_off);
        let known = self.store.entries.get(STARTED_KEY);
        if known.is_some_and(|known| off || known.value == Some(json!("on"))) {
            return;
        }
        let (value, hlc) = if off {
            ("off", seed_hlc(&self.server_id))
        } else {
            ("on", seed_hlc_since(&self.server_id, now_ms()))
        };
        debug_assert!(is_seed_hlc(&hlc));
        self.store.entries.insert(
            STARTED_KEY.to_string(),
            SyncEntry {
                key: STARTED_KEY.to_string(),
                value: Some(json!(value)),
                hlc,
                parent: None,
                origin: self.server_id.clone(),
                origin_name: self.name.clone(),
            },
        );
    }
}
