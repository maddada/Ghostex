//! Unsend between the user's computers: a new install starts without it
//! (packages/settings-catalog/src/unsend.rs), and that is nobody's choice, so it never turns it off
//! on a computer whose user has it.

use std::collections::BTreeSet;

use ghostex_gx_core::settings_sync::{
    is_seed_hlc, seed_hlc, seed_hlc_since, setting_of_sync_key, setting_sync_key, SyncEntry,
    ALWAYS_CATEGORY,
};
use ghostex_settings_catalog::unsend::{self, ASKED_KEY, SWITCH_KEY};
use serde_json::{json, Value};

use super::engine::{now_ms, Engine};

/// "on" or "off": what Unsend is while no computer synced a choice (`always/setting/chatUnsend`).
/// The phone reads it (apps/mobile/app/src/settingsSync/unsend.ts); not a setting, so an older
/// Ghostex passes it on and does nothing with it.
pub(super) const STARTED_KEY: &str = "always/unsendStarted";

impl Engine<'_> {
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

    /// After this computer's edits: "Keep it on" changes no setting, so the answer takes the switch
    /// along, and a computer that started without Unsend follows it.
    pub(super) fn unsend_follows_its_answer(&mut self) {
        let switch = setting_sync_key(ALWAYS_CATEGORY, SWITCH_KEY);
        let on = self
            .settings()
            .and_then(Value::as_object)
            .is_none_or(unsend::is_on);
        self.edit(&switch, Some(Value::Bool(on)));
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
