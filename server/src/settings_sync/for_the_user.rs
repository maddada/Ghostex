//! Turning on Sync and picking a main computer is done by the user.
//!
//! CDXC:SettingsSync 2026-12-29 DECISION:
//! The PM, on the user's behalf: turning on Sync and picking a main computer is done by the user in Settings > Sync, where they see what changes on their other computers before it happens (decision 2026-12-28 in tabs/sync/turn_on.rs). Their paired phone and a terminal outside Ghostex count as them (`Principal::is_users_own_caller`). An agent that tries gets a sentence saying so. Turning a switch off, taking the main computer away, and every switch without a main computer are open to agents.
//! SEE-ALSO: server/src/settings_agent_writable.rs (`sync_switches_refused`), server/src/agent_controls/target.rs (Undo), http.rs here (the routes).

use ghostex_gx_core::settings_sync::{
    primary_of, removed_key, shared_switch_key, SyncCategory, PRIMARY_KEY, SYNC_CATEGORIES,
};
use serde_json::{Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::engine::Engine;
use super::primary::syncs_with;
use super::store::SyncStore;

/// What a refused call is told about a switch.
pub(crate) const SWITCH_REFUSAL: &str = "Sync wasn't turned on, because it would change settings on every computer that follows the main one. Turn it on in Settings > Sync, or from a terminal outside Ghostex.";
/// The same for the switches that could also bring accept-all here, which an agent's own token may
/// not turn on without a main computer either (server/security_gates.rs asks before this module).
pub(crate) const RISKY_SWITCH_REFUSAL: &str =
    "Sync wasn't turned on. Turn it on in Settings > Sync, or from a terminal outside Ghostex.";
/// Undo and adding a computer back, which the same gate keeps from an agent's own token.
pub(crate) const STEP_REFUSAL: &str =
    "Nothing was changed in Sync. Make this change in Settings > Sync.";
/// Also what a pick in GBots is told (gbots/endpoint.rs).
pub(crate) const MAIN_REFUSAL: &str = "The main computer wasn't changed. Pick it in Settings > Sync, or from a terminal outside Ghostex with `ghostex gbots main-computer --use <computer>`.";
const ADD_BACK_REFUSAL: &str = "The main computer wasn't added back, because the others would follow it again. Add it back in Settings > Sync.";

/// Whether `category` is off: for every computer, or in this computer's file, which may be about to
/// turn it off for all.
fn is_off(category: &SyncCategory, syncs: bool, settings: Option<&Value>) -> bool {
    category.available
        && (!syncs
            || settings.and_then(|settings| settings.get(category.setting_key))
                == Some(&Value::Bool(false)))
}

/// The Sync switches a settings patch would turn on while a main computer is set. Anything but
/// `false` counts as on: a cleared switch goes back to its default, which may be on.
pub(crate) fn switches_turned_on(state: &AppState, patch: &Map<String, Value>) -> Vec<String> {
    let on: Vec<&SyncCategory> = SYNC_CATEGORIES
        .iter()
        .filter(|category| {
            patch
                .get(category.setting_key)
                .is_some_and(|value| value != &Value::Bool(false))
        })
        .collect();
    if on.is_empty() {
        return Vec::new();
    }
    let names = |on: Vec<&SyncCategory>| {
        on.into_iter()
            .map(|category| category.setting_key.to_string())
            .collect()
    };
    let store = crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| SyncStore::load(&db).ok());
    // Whether there is a main computer can't be told: the switch stays as it is.
    let Some(store) = store else {
        return names(on);
    };
    if primary_of(&store.entries).is_none() {
        return Vec::new();
    }
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths);
    let settings = settings.as_ref();
    names(
        on.into_iter()
            .filter(|category| {
                let syncs = syncs_with(category.prefix, &store.entries, settings);
                is_off(category, syncs, settings)
            })
            .collect(),
    )
}

impl Engine<'_> {
    /// Answers with the sentence for the user's own steps: `value` for `key` turns Sync on while a
    /// main computer is set, picks one or brings it back.
    pub(super) fn refuse_to_start_following(
        &self,
        key: &str,
        value: Option<&Value>,
    ) -> Result<(), DomainStateError> {
        let main = self.primary().is_some();
        let refusal = if key == PRIMARY_KEY {
            value.is_some().then_some(MAIN_REFUSAL)
        } else if let Some(category) = SYNC_CATEGORIES
            .iter()
            .find(|category| shared_switch_key(category) == key)
        {
            let syncs = self.enabled(&format!("{}/", category.prefix));
            (main && value == Some(&Value::Bool(true)) && is_off(category, syncs, self.settings()))
                .then_some(SWITCH_REFUSAL)
        } else {
            let picked = (self.store.entries.get(PRIMARY_KEY))
                .and_then(|pick| pick.value.as_ref())
                .and_then(|pick| pick["serverId"].as_str());
            (!main && value.is_none() && picked.is_some_and(|id| removed_key(id) == key))
                .then_some(ADD_BACK_REFUSAL)
        };
        let Some(refusal) = refusal else {
            return Ok(());
        };
        crate::audit::record(
            crate::audit::Action::new(
                "settings.ownerOnly",
                "Tried to change settings only you can change",
            )
            .target(key),
            crate::audit::Actor::current(),
            crate::audit::Outcome::Refused(refusal.to_string()),
            None,
        );
        Err(DomainStateError {
            code: "forbidden",
            message: refusal.to_string(),
        })
    }
}

/// A change to `key` that lost against another computer's, listed with its Undo.
#[cfg(test)]
pub(crate) fn list_a_lost_change(state: &AppState, id: &str, key: &str, value: Value) {
    let entry = |hlc: &str, value: Value| ghostex_gx_core::settings_sync::SyncEntry {
        key: key.to_string(),
        value: Some(value),
        hlc: hlc.to_string(),
        parent: None,
        origin: "S9z".to_string(),
        origin_name: "Desk".to_string(),
    };
    super::engine::with_engine(state, |engine| {
        engine.store.notes.push(super::store::SyncNote {
            conflict: ghostex_gx_core::settings_sync::SyncConflict {
                id: id.to_string(),
                kept: entry("0000000000002-000000-S9z", Value::Null),
                lost: entry("0000000000001-000000-S9z", value.clone()),
            },
            text: "Changed on two computers".to_string(),
            at_ms: super::engine::now_ms(),
            undone: false,
        });
        Ok(())
    })
    .expect("a listed change");
}
