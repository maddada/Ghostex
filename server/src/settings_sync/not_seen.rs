//! Nothing starts following the main computer before the user has seen what that changes.
//!
//! CDXC:SettingsSync 2026-12-30 DECISION:
//! User: yes to "Always show what changes before a computer becomes the main one?", for every place that does it, also a Sync switch turned on in the settings file, which goes back off with a notice.
//!
//! CDXC:SettingsSync 2026-12-30 WHY:
//! Computers whose settings differ are never overwritten silently (decision 2026-12-28 in apps/desktop/src/app/window/settings_modal/tabs/sync/turn_on.rs). Each place that picks a main computer or turns a switch on shows what changes and asks; this is the check behind all of them, so a place that forgets to ask, an app from before the question or a settings file with a switch turned on starts nothing. A yes brings the marks of the list it was given to (`seen`), so it counts for that list only: when a computer came back or a setting changed meanwhile, nothing starts and the call gets the new list (`lookAgain`) to ask about. Without marks, only what changes nothing goes through. The marks are no permission: who may do this at all is for_the_user.rs. It holds here, where the change is made, and never as one computer that doesn't follow while the others do: there are no exceptions for one computer (decision 2026-12-05 in gx-core settings_sync/mod.rs). A pick an older phone app sends with its entries is followed as before, with a copy kept first and Go back (follow_main.rs): it is made on the phone already, and refused here this computer would follow another main computer than the others.
//! SEE-ALSO: own_report.rs (`preview`, what changes), gx-core settings_sync/own_report.rs (`preview_marks`).

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_core::settings_sync::{
    removed_key, shared_switch_key, SyncCategory, PRIMARY_KEY, SYNC_CATEGORIES,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::domain::DomainStateError;
use crate::server::AppState;
use crate::settings_agent_writable::with_nothing_saved;

use super::engine::{with_engine, Engine};

/// What a call without marks is told, as an older app or phone shows it. The app says the same when
/// a switch in its file went back off (apps/desktop/src/app/gx_store/settings_sync.rs).
pub(crate) const NOT_SEEN: &str =
    "Settings on your computers would change. Settings > Sync shows what changes before anything does.";

/// What a saved setting that turns a switch on is told (`ghostex settings set`).
const SWITCH_NOT_SEEN: &str = "Sync wasn't turned on, because settings on your computers would change. Settings > Sync shows what changes before anything does.";

/// Refuses a settings patch that turns a Sync switch on while that changes something nobody has
/// seen. It is asked before the app gets the patch, so a save that would be taken back
/// (`keep_unseen_switches_off`) is never answered with "saved".
pub(crate) fn look_before_saving(
    state: &AppState,
    patch: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let keys: Vec<String> = SYNC_CATEGORIES
        .iter()
        .map(|category| category.setting_key)
        .filter(|key| patch.get(*key) == Some(&Value::Bool(true)))
        .map(str::to_string)
        .collect();
    if keys.is_empty() {
        return Ok(());
    }
    let seen_nothing = Seen(Some(BTreeSet::new()));
    match with_engine(state, |engine| {
        engine.look_first(&seen_nothing, &keys, None)
    })? {
        None => Ok(()),
        Some(_) => Err(DomainStateError::bad_request(with_nothing_saved(
            SWITCH_NOT_SEEN,
            patch.len() > keys.len(),
        ))),
    }
}

/// The marks of what the user has said yes to; `None` for a call that names none.
pub(crate) struct Seen(Option<BTreeSet<String>>);

impl Seen {
    /// `seen` in a call's parameters.
    pub(crate) fn of(seen: Option<&Value>) -> Self {
        let marks = seen.and_then(Value::as_array).map(|marks| {
            let marks = marks.iter().filter_map(Value::as_str);
            marks.map(str::to_string).collect()
        });
        Self(marks)
    }

    fn has(&self, part: &Value) -> bool {
        let mark = part["mark"].as_str();
        let marks = self.0.as_ref();
        mark.zip(marks)
            .is_some_and(|(mark, marks)| marks.contains(mark))
    }

    /// Something in `preview` changes a setting on some computer, or can't be told, and isn't in
    /// what was seen.
    fn misses(&self, preview: &Value) -> bool {
        (preview["main"]["known"] != json!(true) && !self.has(preview))
            || list(preview, "categories")
                .iter()
                .any(|category| changes_something(category) && !self.has(category))
    }
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn changes_something(category: &Value) -> bool {
    category["merged"] == json!(true)
        || list(category, "computers").iter().any(|computer| {
            computer["known"] != json!(true) || !list(computer, "changes").is_empty()
        })
}

/// Puts a mark on each part of a preview: short, and the same for the same list from any of the
/// user's computers.
pub(super) fn mark_parts(preview: &mut Value) {
    let main = preview["main"]["serverId"].clone();
    let short = |part: Value| hex::encode(Sha256::digest(part.to_string()))[..12].to_string();
    let known = preview["main"]["known"].clone();
    preview["mark"] = json!(short(json!([main, known])));
    let categories = preview["categories"].as_array_mut();
    for category in categories.into_iter().flatten() {
        // Which one answers and the order it lists them in say nothing about what changes.
        let computers: BTreeMap<&str, Value> = list(category, "computers")
            .iter()
            .filter_map(|computer| {
                let known = json!([computer["known"], computer["changes"]]);
                Some((computer["serverId"].as_str()?, known))
            })
            .collect();
        let mark = short(json!([
            main,
            category["settingKey"],
            category["merged"],
            category["mainKnown"],
            computers,
        ]));
        category["mark"] = json!(mark);
    }
}

impl Engine<'_> {
    /// The list to ask about first, when turning on the switches in `keys`, or using `main` as the
    /// main computer, changes something the user hasn't seen. Refuses a call without marks then.
    pub(super) fn look_first(
        &mut self,
        seen: &Seen,
        keys: &[String],
        main: Option<&str>,
    ) -> Result<Option<Value>, DomainStateError> {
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
            return Ok(None);
        }
        self.fresh_report = true;
        self.export()?;
        let Some(preview) = self.what_would_change(&off, main) else {
            return Ok(None);
        };
        match seen {
            seen if !seen.misses(&preview) => Ok(None),
            Seen(None) => Err(DomainStateError::bad_request(NOT_SEEN)),
            Seen(Some(_)) => Ok(Some(preview)),
        }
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

    /// What changes on the user's computers; `None` when there is no other one.
    fn what_would_change(&self, keys: &[String], main: Option<&str>) -> Option<Value> {
        let another_main = main.is_some_and(|main| main != self.server_id);
        (another_main || !self.other_computers().is_empty())
            .then(|| self.preview(keys, main.map(str::to_string)))
    }

    /// The settings file has switches on that were off for every computer at the last step
    /// (`before`), and no call turned them on: they go back off, and the app says so, unless
    /// nothing changes with them. Without a main computer they turn on for this computer as always.
    pub(super) fn keep_unseen_switches_off(
        &mut self,
        before: &BTreeMap<String, Value>,
        current: &mut BTreeMap<String, Value>,
    ) {
        if self.primary().is_none() {
            return;
        }
        let on = |category: &&SyncCategory| {
            let key = shared_switch_key(category);
            category.available
                && current.get(&key) == Some(&Value::Bool(true))
                && before.get(&key) == Some(&Value::Bool(false))
                && !self.enabled(&format!("{}/", category.prefix))
        };
        let on: Vec<&SyncCategory> = SYNC_CATEGORIES.iter().filter(on).collect();
        for category in on {
            let changes = self.what_would_change(&[category.setting_key.to_string()], None);
            if !changes.is_some_and(|preview| Seen(None).misses(&preview)) {
                continue;
            }
            self.want_back(category.setting_key, Value::Bool(false));
            current.insert(shared_switch_key(category), Value::Bool(false));
            self.store.not_seen = Some(BTreeSet::new());
        }
    }

    /// The app has shown it.
    pub(super) fn not_seen_was_told(&mut self) {
        self.store.not_seen = None;
    }

    /// What to tell this computer's app about it: every app that opens, once, until one has shown
    /// it (`not_seen_was_told`). An app from before this note shows nothing and answers nothing.
    pub(super) fn not_seen_to_tell(&mut self) -> Option<Value> {
        let told = self.store.not_seen.as_mut()?;
        let open = self.state.event_hub.open_apps();
        if open.is_subset(told) {
            return None;
        }
        *told = open;
        Some(json!({
            "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
            "serverId": self.server_id.clone(),
            "type": "settingsSyncNote",
            "note": { "kind": "syncNotSeen" },
        }))
    }
}
