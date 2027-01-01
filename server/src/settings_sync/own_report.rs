//! This computer's report of what it has in the categories it doesn't sync, and what turning a
//! Sync switch on or picking a main computer would change on the user's other computers
//! (gx-core `settings_sync/own_report.rs`).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ghostex_gx_core::settings_sync::{
    category_enabled, changes_for, is_phone_member, member_key, os_name, own_report_key, OwnReport,
    SyncCategory, SYNC_CATEGORIES,
};
use serde_json::{json, Value};

use crate::domain::DomainStateError;

use super::engine::Engine;

/// Sidebar organization merges documents of its own rules, with its own copy (spaces_bridge.rs).
/// Accounts are put together too, and their keys come from who signed in.
const NOT_REPORTED: [&str; 2] = ["spaces", "accounts"];
/// How often a round reads again what isn't in the settings file (accounts, playbooks, Boosts), and
/// every skill's files. A step that shows the report reads them all.
const LISTS_EVERY: Duration = Duration::from_secs(60);
const SKILLS_EVERY: Duration = Duration::from_secs(10 * 60);

/// One of the user's other computers.
pub(super) struct OtherComputer {
    pub(super) server_id: String,
    pub(super) name: String,
}

fn reported() -> impl Iterator<Item = &'static SyncCategory> {
    SYNC_CATEGORIES
        .iter()
        .filter(|category| category.available && !NOT_REPORTED.contains(&category.prefix))
}

impl Engine<'_> {
    /// Keeps this computer's report current. Without a main computer it covers every category (one
    /// may be picked any time); with one, only what doesn't follow it.
    pub(super) fn report_own_values(&mut self) -> Result<(), DomainStateError> {
        if !self.store.met_a_computer() {
            return Ok(());
        }
        let key = own_report_key(&self.server_id);
        let known = OwnReport::of(&self.store.entries, &self.server_id);
        let mut report = OwnReport {
            system: os_name().to_string(),
            switches: SYNC_CATEGORIES
                .iter()
                .filter(|category| category.available)
                .filter(|category| category_enabled(category, self.settings()))
                .map(|category| category.prefix.to_string())
                .collect(),
            ..OwnReport::default()
        };
        let has_main = self.primary().is_some();
        for category in reported() {
            let prefix = category.prefix;
            if has_main && self.enabled(&format!("{prefix}/")) {
                continue;
            }
            if !self.fresh_report && !due(prefix) {
                if let Some(known) = known.as_ref().filter(|known| known.covers(prefix)) {
                    report.keep(prefix, known);
                    continue;
                }
            }
            if !self.category_ready(prefix)? {
                if let Some(known) = known.as_ref().filter(|known| known.covers(prefix)) {
                    report.keep(prefix, known);
                }
                continue;
            }
            let (values, defaults) = self.category_values(prefix)?;
            report.add(prefix, &values, &defaults);
        }
        self.edit(&key, Some(report.to_value()));
        Ok(())
    }

    /// The user's other computers, until one is removed in Settings > Sync: also those this one
    /// never met itself, or not lately. One without a report has settings nobody here knows.
    pub(super) fn other_computers(&self) -> Vec<OtherComputer> {
        self.store
            .entries
            .range("group/member/".to_string()..)
            .map_while(|(key, entry)| Some((key.strip_prefix("group/member/")?, entry)))
            .filter(|(id, entry)| {
                entry.value.is_some()
                    && *id != self.server_id
                    && !is_phone_member(id)
                    && !self.removed(id)
            })
            .map(|(id, _)| OtherComputer {
                server_id: id.to_string(),
                name: self.member_name(id),
            })
            .collect()
    }

    pub(super) fn member_name(&self, server_id: &str) -> String {
        self.store
            .entries
            .get(&member_key(server_id))
            .and_then(|entry| entry.value.as_ref()?.get("name")?.as_str())
            .unwrap_or(server_id)
            .to_string()
    }

    /// Turns Everything else on by itself on the main computer once every other computer has
    /// reported and none of them would change; otherwise Settings > Sync offers it
    /// ([`Engine::offers_everything_else`]).
    pub(super) fn offer_everything_else(&mut self) {
        use ghostex_gx_core::settings_sync::{EVERYTHING_ELSE_CATEGORY, EVERYTHING_ELSE_SWITCH};
        if self.store.everything_else_decided {
            return;
        }
        if self
            .settings()
            .is_some_and(|settings| settings.get(EVERYTHING_ELSE_SWITCH).is_some())
        {
            self.store.everything_else_decided = true;
            return;
        }
        if !self.offers_everything_else() {
            return;
        }
        let Some(own) = OwnReport::of(&self.store.entries, &self.server_id) else {
            return;
        };
        // Per computer: how many settings would change there, `None` while it isn't known.
        let changing: Vec<Option<usize>> = self
            .other_computers()
            .iter()
            .map(|other| {
                let theirs = OwnReport::of(&self.store.entries, &other.server_id)?;
                Some(changes_for(&own, &theirs, EVERYTHING_ELSE_CATEGORY)?.len())
            })
            .collect();
        let something_known = changing
            .iter()
            .any(|count| count.is_some_and(|count| count > 0));
        let nothing_changes = changing.iter().all(|count| *count == Some(0));
        if nothing_changes {
            self.store.everything_else_decided = true;
            self.store.everything_else_by_default = true;
            self.switch_on_unset(false);
        } else if something_known
            && !self.store.everything_else_told
            && self.state.event_hub.has_open_app()
        {
            self.store.everything_else_told = true;
            self.state.event_hub.broadcast(json!({
                "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
                "serverId": self.server_id.clone(),
                "type": "settingsSyncNote",
                "note": { "kind": "offerEverythingElse", "mainName": self.name.clone() },
            }));
        }
    }

    /// Whether this main computer still has to ask about Everything else.
    pub(super) fn offers_everything_else(&self) -> bool {
        !self.store.everything_else_decided
            && self.is_primary()
            && !self.other_computers().is_empty()
    }

    /// What each of the other computers would get instead of its own: for the switches in `keys`
    /// turned on, or with `main` picked as the main computer (then by its own switches).
    pub(super) fn preview(&self, keys: &[String], main: Option<String>) -> Value {
        let picking = main.is_some();
        let main_id = main
            .or_else(|| self.primary().map(|primary| primary.server_id))
            .unwrap_or_else(|| self.server_id.clone());
        let main_report = OwnReport::of(&self.store.entries, &main_id);
        // What follows the main computer of today is the same everywhere already.
        let followed = |category: &SyncCategory| {
            picking && self.primary().is_some() && self.enabled(&format!("{}/", category.prefix))
        };
        let categories: Vec<Value> = SYNC_CATEGORIES
            .iter()
            .filter(|category| category.available)
            .filter(|category| !followed(category))
            .filter(|category| match (&main_report, picking) {
                (Some(report), true) => report.switches.iter().any(|on| on == category.prefix),
                (None, true) => false,
                _ => keys.iter().any(|key| key == category.setting_key),
            })
            .map(|category| {
                let merged = NOT_REPORTED.contains(&category.prefix);
                let computers: Vec<Value> = self
                    .other_computers()
                    .into_iter()
                    .chain((main_id != self.server_id).then(|| OtherComputer {
                        server_id: self.server_id.clone(),
                        name: self.name.clone(),
                    }))
                    .filter(|other| other.server_id != main_id)
                    .filter(|_| !merged)
                    .map(|other| {
                        let changes = main_report.as_ref().and_then(|main| {
                            let theirs = OwnReport::of(&self.store.entries, &other.server_id)?;
                            changes_for(main, &theirs, category.prefix)
                        });
                        json!({
                            "serverId": other.server_id,
                            "name": other.name,
                            "thisComputer": other.server_id == self.server_id,
                            // Not known: an older Ghostex there, or it hasn't been met since.
                            "known": changes.is_some(),
                            "changes": changes
                                .unwrap_or_default()
                                .into_iter()
                                .map(|change| json!({
                                    "title": change.title,
                                    "from": change.from,
                                    "to": change.to,
                                }))
                                .collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                json!({
                    "settingKey": category.setting_key,
                    "label": category.label,
                    // Put together from every computer; not told apart one by one.
                    "merged": merged && !self.other_computers().is_empty(),
                    // `false`: the main computer hasn't said what it has here, as right after this
                    // switch went off. Nothing can be told apart then.
                    "mainKnown": merged
                        || main_report
                            .as_ref()
                            .is_some_and(|report| report.covers(category.prefix)),
                    "computers": computers,
                })
            })
            .collect();
        let mut preview = json!({
            "main": {
                "serverId": main_id,
                "name": self.member_name(&main_id),
                "known": main_report.is_some(),
            },
            "picking": picking,
            "categories": categories,
        });
        super::not_seen::mark_parts(&mut preview);
        preview
    }
}

/// Whether a round reads category `prefix` again: always for one of only settings-file values, which
/// this step has read anyway.
fn due(prefix: &'static str) -> bool {
    let every = match prefix {
        "skills" => SKILLS_EVERY,
        "agents" | "agentRoster" | "boosts" | "coordinator" | "autopilot" => LISTS_EVERY,
        _ => return true,
    };
    static LAST: Mutex<BTreeMap<&'static str, Instant>> = Mutex::new(BTreeMap::new());
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if last.get(prefix).is_some_and(|at| at.elapsed() < every) {
        return false;
    }
    last.insert(prefix, Instant::now());
    true
}
