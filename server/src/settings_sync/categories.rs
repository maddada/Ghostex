//! The categories that sync values rather than documents: Appearance, Agent defaults, Agents,
//! Skills, Accounts, Sounds and notifications, Keybindings and Coordinator, and Sidebar
//! organization's sidebar settings and Session Tags (which keys: gx-core
//! `settings_sync/settings_keys.rs` and `settings_sync/lists.rs`; the lists' reads and writes:
//! lists_bridge.rs).
//!
//! CDXC:SettingsSync 2026-11-06 WHY:
//! Settings-file values reach this computer through the running desktop app's `updateSettingsPatch`, like every settings write (CDXC:Settings 2026-09-09 in ghostex_cli/settings.rs), so the app normalizes and applies them at once; while the app is closed they wait for the next round. Turning a category on (or its first sync, or a setting an update added to it) takes this computer's own values in with `seed_hlc`, older than any real edit and without the ones still at their default, so it never overrides what another computer already synced; it only fills in what nobody did.

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_core::settings_sync::{
    category_setting_keys, category_setting_values, hlc_wall_ms, key_category, seed_hlc,
    setting_of_sync_key, shared_switch_is_current, SyncConflict, SyncEntry, ALWAYS_CATEGORY,
    PRIMARY_CATEGORY, PRIMARY_KEY,
};
use serde_json::{Map, Value};

use crate::domain::DomainStateError;

use super::autopilot_bridge::{AUTOPILOT_CATEGORY, AUTOPILOT_KEY};
use super::boosts_bridge::BOOSTS_CATEGORY;
use super::engine::Engine;
use super::lists_bridge::LIST_CATEGORIES;
use super::sidebar_tags::is_session_tag_key;
use super::spaces_bridge::{project_repo_keys, KeyBy};

/// Every category but Spaces, in Settings > Sync order.
const VALUE_CATEGORIES: [&str; 11] = [
    "appearance",
    "agents",
    "agentRoster",
    "skills",
    "accounts",
    BOOSTS_CATEGORY,
    "sounds",
    "keybindings",
    "coordinator",
    AUTOPILOT_CATEGORY,
    ghostex_gx_core::settings_sync::EVERYTHING_ELSE_CATEGORY,
];

/// Sidebar organization (`spaces`): its Spaces and groups are documents (spaces_bridge.rs), and
/// its sidebar settings and Session Tags are values, synced here like the other categories'.
const SIDEBAR_ORGANIZATION: &str = "spaces";

/// The categories that sync values here: every category above, and Sidebar organization's
/// settings and Session Tags.
fn value_categories() -> impl Iterator<Item = &'static str> {
    // The shared Sync switches go first, so a switch changed here decides this step's categories.
    [ghostex_gx_core::settings_sync::PRIMARY_CATEGORY]
        .into_iter()
        .chain(VALUE_CATEGORIES)
        .chain([SIDEBAR_ORGANIZATION, ALWAYS_CATEGORY])
}

/// A key of category `prefix` that this file reads and writes: for Sidebar organization only its
/// settings and Session Tags (its Spaces, groups and projects' places are spaces_bridge.rs's).
fn value_key(prefix: &str, key: &str) -> bool {
    prefix != SIDEBAR_ORGANIZATION || setting_of_sync_key(key).is_some() || is_session_tag_key(key)
}

const MODEL_PIN_PREFIX: &str = "agents/modelPin/";
const PLAYBOOK_ALL: &str = "coordinator/playbook/all";
/// A project's playbook keyed by its repository alone, before #488's follow-up: every folder of
/// one monorepo shared it. Kept in the entries for computers that still read it, never written or
/// deleted by a computer that keys by folder.
const PLAYBOOK_PROJECT_PREFIX: &str = "coordinator/playbook/project/";
/// A project's playbook keyed by its repository and its folder inside it
/// (`unified_sidebar::project_repo_key`), as Spaces are.
const PLAYBOOK_FOLDER_PREFIX: &str = "coordinator/playbook/folder/";
const PLAYBOOK_OVERRIDES: &str = "coordinator/playbook/overrides";
/// The user's default coordinator setup (coordinators/setup.rs): which agents do which work, the
/// low-usage rule, accounts never used and computers. It shapes what coordinators tell threads, so
/// it is logged with the playbooks.
const SETUP_DEFAULTS: &str = "coordinator/setup/defaults";
pub(super) const WORK_KINDS: &str = "coordinator/setup/workKinds/v1";
/// The user marked the coordinator flow page seen, so no coordinator sends it again
/// (coordinators/setup.rs `flow_page_seen`).
const FLOW_SEEN: &str = "coordinator/setup/flowSeen";

/// The prefix project playbooks sync under, and project id → key under it.
type PlaybookKeys = (&'static str, Vec<(String, String)>);

/// Keys that carry what agents are told or run: coordinator playbooks, the user's own skills and
/// the agents' commands.
fn carries_agent_instructions(key: &str) -> bool {
    key.starts_with(crate::boosts::SYNC_CUSTOM_PREFIX)
        || key.starts_with(crate::boosts::SYNC_PROMPT_PREFIX)
        || key.starts_with("coordinator/playbook/")
        || matches!(key, SETUP_DEFAULTS | WORK_KINDS)
        || key.starts_with(ghostex_gx_core::settings_sync::OWN_SKILL_KEY_PREFIX)
        || key.starts_with(ghostex_gx_core::settings_sync::AGENT_KEY_PREFIX)
}

/// CDXC:Security 2026-11-08 WHY: a playbook, a skill or an agent's command that arrives from another computer becomes what this computer's agents are told or run, so it is a way to put words into a coordinator from elsewhere (the design review, GitHub #495, section 5). These categories sync only when the user turns them on (CDXC:SettingsSync 2026-11-07 DECISION in gx-core lists.rs); each such change is recorded in the security log with its notification, so the user sees it when it happens. Holding them for the owner's approval is the approvals gate's part.
fn log_incoming_instructions(wanted: &[(String, Option<Value>, String)]) {
    for (key, _, origin) in wanted {
        if !carries_agent_instructions(key) {
            continue;
        }
        let what = if key.starts_with("boosts/") {
            "A Boost"
        } else if key.starts_with("coordinator/playbook/") {
            "A coordinator playbook"
        } else if matches!(key.as_str(), SETUP_DEFAULTS | WORK_KINDS) {
            "The coordinator setup"
        } else if key.starts_with(ghostex_gx_core::settings_sync::OWN_SKILL_KEY_PREFIX) {
            "A skill"
        } else {
            "An agent's command"
        };
        crate::audit::record(
            crate::audit::Action::new(
                "settingsSync.instructions",
                format!("{what} changed by settings sync from {origin}"),
            )
            .target(key.clone()),
            crate::audit::Actor::SettingsSync {
                computer: origin.clone(),
            },
            crate::audit::Outcome::Done,
            None,
        );
    }
}

/// One of the single settings a primary computer replaces even where it has none (a model pin, the
/// coordinator's playbooks and setup; a project's playbook only for a project it has), unlike the
/// settings rows (one it lacks belongs to another system) and the lists kept item by item.
fn single_setting_key(key: &str, playbook_prefix: &str, repos: &[(String, String)]) -> bool {
    match key.strip_prefix(playbook_prefix) {
        Some(repo) => repos.iter().any(|(_, known)| known == repo),
        None => {
            key.starts_with(MODEL_PIN_PREFIX)
                || [
                    PLAYBOOK_ALL,
                    PLAYBOOK_OVERRIDES,
                    SETUP_DEFAULTS,
                    WORK_KINDS,
                    FLOW_SEEN,
                    AUTOPILOT_KEY,
                ]
                .contains(&key)
        }
    }
}

/// CDXC:Permissions 2026-12-12 WHY:
/// A paired phone sets a single computer's level, even when that computer is a headless WSL server next to a Windows host. Older Agent defaults entries carry the Full permissions switch, which can change the level on another computer. Ignore the entire preset in stored and incoming sync data, including entries relayed by a phone.
pub(super) fn is_permission_setting(key: &str) -> bool {
    use ghostex_settings_catalog::{
        folder_trust::{TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING, TRUST_PROJECT_FOLDERS_SETTING},
        never_stop::{NEVER_STOP_CONFIRMED_SETTING, NEVER_STOP_SETTING},
        permission_level::{ACCEPT_ALL_SETTING, LEVEL_KEYS},
    };
    setting_of_sync_key(key).is_some_and(|setting| {
        LEVEL_KEYS.contains(&setting)
            || matches!(
                setting,
                ACCEPT_ALL_SETTING
                    | NEVER_STOP_SETTING
                    | NEVER_STOP_CONFIRMED_SETTING
                    | TRUST_PROJECT_FOLDERS_SETTING
                    | TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING
            )
    })
}

/// "No choice" on the Claude and Codex sign-ins (`{}`, the default), which never replaces a saved
/// choice: a file reset to its defaults or an older copy says it, and as an edit it would turn
/// reading back on for every computer (CDXC:AgentDataAccess 2026-11-29 in
/// server/src/agent_data_access.rs).
fn drops_sign_ins_choice(key: &str, value: &Value) -> bool {
    setting_of_sync_key(key) == Some(crate::agent_data_access::SIGN_INS_SETTING)
        && value.as_object().is_some_and(serde_json::Map::is_empty)
}

/// The deletion of a settings row, which only says that the computer that wrote it doesn't have the
/// row: every version keeps a value, at least the default, for each setting it knows.
///
/// CDXC:SettingsSync 2026-12-24 WHY: a computer that went back to an older Ghostex, or an older one
/// next to a newer one, no longer knew some synced settings and sent them as deleted, and every
/// other computer then put them back to their default. So a setting missing here is never sent as
/// deleted, a deletion that arrives (older versions still send them) changes nothing here, and
/// [`Engine::keep_dropped_settings`] answers it with the value it replaced.
fn is_dropped_setting(entry: &SyncEntry) -> bool {
    entry.value.is_none() && setting_of_sync_key(&entry.key).is_some()
}

impl Engine<'_> {
    /// The settings `incoming` deletes, each with the value to keep: the synced one, else what this
    /// computer has, unless that is only how Unsend started here (unsend_start.rs).
    pub(super) fn settings_dropped_by(&self, incoming: &[SyncEntry]) -> Vec<(String, Value)> {
        incoming
            .iter()
            .filter(|entry| is_dropped_setting(entry))
            .filter_map(|entry| {
                let synced = self
                    .store
                    .entries
                    .get(&entry.key)
                    .and_then(|known| known.value.clone());
                let value = synced.or_else(|| {
                    if self.unsend_only_started_so(&entry.key) {
                        return None;
                    }
                    let (mut own, _) =
                        category_setting_values(key_category(&entry.key), self.settings());
                    own.remove(&entry.key)
                })?;
                Some((entry.key.clone(), value))
            })
            .collect()
    }

    /// After a merge: writes the settings another computer deleted again as newer edits, so every
    /// computer keeps them, and leaves out the notes about them ([`is_dropped_setting`]).
    pub(super) fn keep_dropped_settings(
        &mut self,
        dropped: Vec<(String, Value)>,
        conflicts: Vec<SyncConflict>,
    ) -> Vec<SyncConflict> {
        for (key, value) in dropped {
            if self.store.entries.get(&key).is_some_and(is_dropped_setting) {
                self.edit(&key, Some(value));
            }
        }
        conflicts
            .into_iter()
            .filter(|conflict| {
                !is_dropped_setting(&conflict.kept) && !is_dropped_setting(&conflict.lost)
            })
            .collect()
    }

    /// What this computer has for category `prefix`, by synced key, and the keys still at their
    /// default (a fresh computer's defaults never seed).
    pub(super) fn category_values(
        &self,
        prefix: &str,
    ) -> Result<(BTreeMap<String, Value>, BTreeSet<String>), DomainStateError> {
        let (mut values, mut defaults) = category_setting_values(prefix, self.settings());
        match prefix {
            "agents" => {
                for (family, pin) in crate::agent_model_pins::default_pins() {
                    values.insert(format!("{MODEL_PIN_PREFIX}{family}"), pin);
                }
            }
            "coordinator" => {
                let (all, projects) = crate::coordinators::synced_playbooks(self.db)?;
                if let Some(overrides) = crate::coordinators::synced_playbook_overrides(self.db)? {
                    values.insert(PLAYBOOK_OVERRIDES.to_string(), overrides);
                }
                if let Some(setup) = crate::coordinators::synced_setup_default(self.db)? {
                    values.insert(SETUP_DEFAULTS.to_string(), setup);
                }
                if let Some(work) = crate::coordinators::synced_work_kinds(self.db)? {
                    values.insert(WORK_KINDS.to_string(), work);
                }
                if let Some(seen) = crate::coordinators::synced_flow_page_seen(self.db)? {
                    values.insert(FLOW_SEEN.to_string(), seen);
                }
                if let Some(all) = all {
                    values.insert(PLAYBOOK_ALL.to_string(), all);
                }
                let (key_prefix, repos) = self.playbook_keys()?;
                for (project_id, copy) in projects {
                    if let Some((_, repo)) = repos.iter().find(|(id, _)| *id == project_id) {
                        values.insert(format!("{key_prefix}{repo}"), copy);
                    }
                }
            }
            prefix if LIST_CATEGORIES.contains(&prefix) => values.extend(self.list_values(prefix)?),
            SIDEBAR_ORGANIZATION => values.extend(self.session_tag_values()?),
            BOOSTS_CATEGORY => values.extend(self.boost_values()?),
            ALWAYS_CATEGORY => values.extend(crate::achievements::synced_values(self.db)),
            AUTOPILOT_CATEGORY => {
                let (value, default) = super::autopilot_bridge::autopilot_value(self.state);
                values.insert(AUTOPILOT_KEY.to_string(), value);
                if default {
                    defaults.push(AUTOPILOT_KEY.to_string());
                }
            }
            _ => {}
        }
        Ok((values, defaults.into_iter().collect()))
    }

    /// The keys of category `prefix` another computer wrote that the primary taking it over
    /// doesn't have, among the single settings it replaces: model pins, the coordinator's
    /// playbooks and setup (a project's playbook only for a project the primary has too). Settings
    /// rows (one the primary lacks belongs to another system) and lists kept item by item (Spaces,
    /// agents, skills, accounts, Session Tags) are left to merge.
    fn missing_on_primary(
        &self,
        prefix: &str,
        current: &BTreeMap<String, Value>,
    ) -> Result<Vec<String>, DomainStateError> {
        if !matches!(prefix, "agents" | "coordinator" | AUTOPILOT_CATEGORY) {
            return Ok(Vec::new());
        }
        let (playbook_prefix, repos) = self.playbook_keys()?;
        Ok(self
            .store
            .entries
            .values()
            .filter(|entry| key_category(&entry.key) == prefix && entry.value.is_some())
            .filter(|entry| !current.contains_key(&entry.key))
            .filter(|entry| !self.playbook_entry_ignored(entry, current))
            .filter(|entry| single_setting_key(&entry.key, playbook_prefix, &repos))
            .map(|entry| entry.key.clone())
            .collect())
    }

    /// On the primary, after a merge: a single setting another computer wrote before the pick
    /// that arrives only after the takeover (so the takeover couldn't remove it) and that the
    /// primary doesn't have is removed now, as the takeover would have.
    pub(super) fn take_over_late(&mut self, arrived: &[String]) {
        if !self.is_primary() || self.store.primary_taken.is_none() {
            return;
        }
        let Some(pick) = self
            .store
            .entries
            .get(PRIMARY_KEY)
            .map(|entry| entry.hlc.clone())
        else {
            return;
        };
        let Ok((playbook_prefix, repos)) = self.playbook_keys() else {
            return;
        };
        let late: Vec<String> = arrived
            .iter()
            .filter(|key| {
                let prefix = key_category(key);
                matches!(prefix, "agents" | "coordinator")
                    && self.enabled(&format!("{prefix}/"))
                    && single_setting_key(key, playbook_prefix, &repos)
            })
            .filter(|key| {
                self.store.entries.get(*key).is_some_and(|entry| {
                    entry.value.is_some() && entry.hlc < pick && entry.origin != self.server_id
                })
            })
            .cloned()
            .collect();
        for key in late {
            self.take_over(&key, None);
        }
    }

    /// The prefix project playbooks sync under here and each project's key under it.
    fn playbook_keys(&self) -> Result<PlaybookKeys, DomainStateError> {
        let (prefix, key_by) = if self.store.playbooks_keyed_by_folder {
            (PLAYBOOK_FOLDER_PREFIX, KeyBy::RepositoryAndFolder)
        } else {
            (PLAYBOOK_PROJECT_PREFIX, KeyBy::Repository)
        };
        let keys = project_repo_keys(self.db, &self.server_id, &self.store.entries, key_by)?;
        Ok((prefix, keys.repos))
    }

    /// A Coordinator entry this computer neither takes in nor tells about: a repository-only
    /// playbook once playbooks are keyed by folder here, and a folder playbook another computer
    /// only seeded where this one already has that project's playbook.
    ///
    /// CDXC:SettingsSync 2026-11-08 WHY:
    /// #488's follow-up: keyed by repository alone, every folder project of one monorepo shared one playbook key, so another computer gave only the first of them a playbook. Playbooks now sync under `coordinator/playbook/folder/<repository#folder>` (the Spaces rule). Switching keys must not delete or overwrite anything elsewhere: the old `…/project/` entries stay as they are for computers that still read them (this one stops reading them, since it can't tell which folder one was for), and each computer seeds its folder playbooks (`seed_hlc`, older than any real edit), which only fill a project that has no playbook on another computer and never replace one it has.
    fn playbook_entry_ignored(&self, entry: &SyncEntry, current: &BTreeMap<String, Value>) -> bool {
        (self.store.playbooks_keyed_by_folder && entry.key.starts_with(PLAYBOOK_PROJECT_PREFIX))
            || (entry.key.starts_with(PLAYBOOK_FOLDER_PREFIX)
                && hlc_wall_ms(&entry.hlc) == 0
                && current.contains_key(&entry.key))
    }

    /// Once, when every project's repository root is known: project playbooks move to keys by
    /// repository and folder, seeding this computer's under the new keys (CDXC:SettingsSync
    /// 2026-11-08 above) and forgetting the old keys without deleting them anywhere.
    fn key_playbooks_by_folder(&mut self) -> Result<(), DomainStateError> {
        if self.store.playbooks_keyed_by_folder || !self.enabled("coordinator/") {
            return Ok(());
        }
        let keys = project_repo_keys(
            self.db,
            &self.server_id,
            &self.store.entries,
            KeyBy::RepositoryAndFolder,
        )?;
        if !keys.remotes_probed {
            return Ok(());
        }
        self.store.playbooks_keyed_by_folder = true;
        // Before the first sync of this category everything seeds anyway.
        if !self.store.value_baselines.contains_key("coordinator") {
            return Ok(());
        }
        let (current, _) = self.category_values("coordinator")?;
        let seeds: Vec<(String, Value)> = current
            .into_iter()
            .filter(|(key, _)| key.starts_with(PLAYBOOK_FOLDER_PREFIX))
            .collect();
        for (key, value) in &seeds {
            if !self.store.entries.contains_key(key) {
                self.store.entries.insert(
                    key.clone(),
                    SyncEntry {
                        key: key.clone(),
                        value: Some(value.clone()),
                        hlc: seed_hlc(&self.server_id),
                        parent: None,
                        origin: self.server_id.clone(),
                        origin_name: self.name.clone(),
                    },
                );
            }
        }
        if let Some(baseline) = self.store.value_baselines.get_mut("coordinator") {
            baseline.retain(|key, _| !key.starts_with(PLAYBOOK_PROJECT_PREFIX));
            baseline.extend(seeds);
        }
        Ok(())
    }

    /// Whether category `prefix` can sync this step. Coordinator waits until every project's git
    /// origin and repository root are probed (a moment after gxserver starts).
    ///
    /// CDXC:SettingsSync 2026-11-08 WHY:
    /// Until then a project's playbook key falls back to its folder name (`dir:trading`), so the first step after every start deleted each repository's playbook key on every computer and wrote `dir:` copies; found proving #488's follow-up on two throwaway gxservers.
    pub(super) fn category_ready(&self, prefix: &str) -> Result<bool, DomainStateError> {
        match prefix {
            "coordinator" => {}
            "skills" => return Ok(super::lists_bridge::skills_folder_readable(self.state)),
            BOOSTS_CATEGORY => return Ok(crate::boosts::saved_file_readable(&self.state.paths)),
            _ => return Ok(true),
        }
        let keys = project_repo_keys(
            self.db,
            &self.server_id,
            &self.store.entries,
            KeyBy::Repository,
        )?;
        Ok(keys.remotes_probed)
    }

    /// Takes this computer's `value` in as a seed, older than any real edit, unless the entries
    /// already hold the key: it only fills in what no computer synced. A deleted setting counts as
    /// one no computer synced ([`is_dropped_setting`]).
    fn seed(&mut self, key: &str, value: &Value) {
        if self.store.entries.get(key).is_some_and(|entry| {
            !is_dropped_setting(entry) && !super::unsend_start::is_nobodys_choice(entry)
        }) {
            return;
        }
        self.store.entries.insert(
            key.to_string(),
            SyncEntry {
                key: key.to_string(),
                value: Some(value.clone()),
                hlc: seed_hlc(&self.server_id),
                parent: None,
                origin: self.server_id.clone(),
                origin_name: self.name.clone(),
            },
        );
    }

    /// Takes what changed in each value category since the last sync into the entries. "No choice"
    /// on the sign-ins is never taken as an edit ([`drops_sign_ins_choice`]); the import then
    /// hands the saved choice back to this computer.
    pub(super) fn export_values(&mut self) -> Result<(), DomainStateError> {
        self.key_playbooks_by_folder()?;
        for prefix in value_categories() {
            if !self.enabled(&format!("{prefix}/")) {
                // Turned off: the next time it is on, this computer's values seed again.
                self.forget_baseline(prefix);
                continue;
            }
            if !self.category_ready(prefix)? {
                continue;
            }
            // The Boosts file stays once it is written, so a damaged or missing one is a loss, not
            // the user deleting every Boost: the entries give them back in the import.
            if prefix == BOOSTS_CATEGORY && crate::boosts::saved_file_lost(&self.state.paths) {
                if let Some(baseline) = self.store.value_baselines.get_mut(prefix) {
                    baseline.clear();
                }
            }
            let (mut current, mut defaults) = self.category_values(prefix)?;
            // CDXC:Spaces 2026-12-12 WHY: the catalog keeps true for older profiles. A new
            // computer's initial false must not turn Spaces off on those computers when it
            // joins sync. Once a baseline exists, changes in either direction are real edits.
            let key = ghostex_gx_core::settings_sync::setting_sync_key(
                prefix,
                ghostex_settings_catalog::spaces::SWITCH_KEY,
            );
            if prefix == SIDEBAR_ORGANIZATION
                && !(self.store.value_baselines.get(prefix))
                    .is_some_and(|baseline| baseline.contains_key(&key))
                && match self.windows_app_profile() {
                    Some(app) => super::settings_file_owner::spaces_started_off(&app),
                    None => crate::native_mode_default::spaces_started_off(&self.state.paths),
                }
            {
                if current.get(&key) == Some(&Value::Bool(false)) {
                    defaults.insert(key);
                } else if self
                    .settings()
                    .and_then(|s| s.get(ghostex_settings_catalog::spaces::SWITCH_KEY))
                    == Some(&Value::Bool(true))
                {
                    defaults.remove(&key);
                }
            }
            if prefix == ALWAYS_CATEGORY {
                self.unsend_start_is_no_choice(&mut defaults);
            }
            // The Session Tags list an older app saved without the status entries went in with
            // them put back; the baseline still takes the list as saved here (sidebar_tags.rs).
            let repaired_key = (prefix == SIDEBAR_ORGANIZATION
                && self.keep_status_entries_exported(&current))
            .then(super::sidebar_tags::tag_list_key);
            if !self.store.value_baselines.contains_key(prefix) {
                self.start_copy_over(prefix, &current)?;
            } else if prefix == PRIMARY_CATEGORY {
                let before = self.store.value_baselines[prefix].clone();
                self.keep_unseen_switches_off(&before, &mut current);
            }
            match self.store.value_baselines.get(prefix).cloned() {
                None if self.takes_over(prefix) => {
                    for (key, value) in &current {
                        if !drops_sign_ins_choice(key, value) {
                            self.take_over(key, Some(value.clone()));
                        }
                    }
                    for key in self.missing_on_primary(prefix, &current)? {
                        self.take_over(&key, None);
                    }
                }
                // The shared Sync switches are the primary's to seed (it takes them over); another
                // computer only writes one when its own switch is changed after this.
                None if prefix == PRIMARY_CATEGORY => {}
                None => {
                    for (key, value) in &current {
                        if !defaults.contains(key) {
                            self.seed(key, value);
                        }
                    }
                }
                Some(baseline) => {
                    // A switch that came with an update after this computer was picked: the others
                    // follow the main computer's, so it says it, on or off.
                    if prefix == PRIMARY_CATEGORY && self.is_primary() {
                        for (key, value) in &current {
                            let said = self.store.entries.get(key).is_some_and(|entry| {
                                shared_switch_is_current(&self.store.entries, entry)
                            });
                            if !said {
                                self.take_over(key, Some(value.clone()));
                            }
                        }
                    }
                    for (key, value) in &current {
                        if repaired_key.as_ref() == Some(key) {
                            continue;
                        }
                        // Older versions keep the entry but drop our separate baseline.
                        // Import a newer entry before treating the old local document as an edit.
                        if key == WORK_KINDS
                            && !baseline.contains_key(key)
                            && self
                                .store
                                .entries
                                .get(key)
                                .is_some_and(|entry| entry.value.is_some())
                        {
                            continue;
                        }
                        if baseline.contains_key(key) || setting_of_sync_key(key).is_none() {
                            if baseline.get(key) != Some(value)
                                && !drops_sign_ins_choice(key, value)
                                && self.edit(key, Some(value.clone()))
                                && setting_of_sync_key(key)
                                    == Some(ghostex_settings_catalog::unsend::ASKED_KEY)
                            {
                                self.unsend_follows_its_answer();
                            }
                            continue;
                        }
                        // A setting new to this computer's baseline (an update brought it, or its
                        // value only now fits a patch) is taken in as a seed, like a first sync,
                        // so updating never overrides what another computer already chose, such
                        // as Don't allow on the sign-ins (CDXC:AgentDataAccess 2026-11-29).
                        if !defaults.contains(key) {
                            self.seed(key, value);
                        }
                    }
                    // An extension's skill leaves this computer's values when the extension is
                    // turned off or once it is known to be one (lists_bridge.rs): it goes from
                    // the baseline without a deletion, so no other computer loses it.
                    let extension_skills = super::lists_bridge::extension_skill_names(self.state);
                    // CDXC:SettingsSync 2026-12-24 WHY: a skill that is still here but can't be
                    // sent (too large, a linked folder, unreadable) read as deleted, and every
                    // other computer removed it. It keeps its place in the baseline, so only its
                    // folder going away is a deletion.
                    let unsent = match prefix {
                        "skills" => super::lists_bridge::unsent_skill_keys(self.state, &current),
                        _ => Default::default(),
                    };
                    for (key, value) in baseline {
                        if current.contains_key(&key)
                            || super::lists_bridge::is_extension_skill_key(&key, &extension_skills)
                        {
                            continue;
                        }
                        if unsent.contains(&key) {
                            current.insert(key, value);
                        } else if setting_of_sync_key(&key).is_none() {
                            self.edit(&key, None);
                        }
                    }
                }
            }
            self.store
                .value_baselines
                .insert(prefix.to_string(), current);
        }
        Ok(())
    }

    /// Makes this computer say what the entries say: remembered models and playbooks are written
    /// here; the settings-file values are returned as one patch for the app to save.
    pub(super) fn import_values(&mut self) -> Result<Map<String, Value>, DomainStateError> {
        let mut patch = Map::new();
        for prefix in value_categories() {
            if !self.enabled(&format!("{prefix}/")) || !self.category_ready(prefix)? {
                continue;
            }
            let (current, _) = self.category_values(prefix)?;
            let known_settings = category_setting_keys(prefix);
            let extension_skills = super::lists_bridge::extension_skill_names(self.state);
            let unsent_skills = match prefix {
                "skills" => super::lists_bridge::unsent_skill_keys(self.state, &current),
                _ => Default::default(),
            };
            let wanted: Vec<(String, Option<Value>, String)> = self
                .store
                .entries
                .values()
                .filter(|entry| key_category(&entry.key) == prefix && value_key(prefix, &entry.key))
                .filter(|entry| entry.key != super::unsend_start::STARTED_KEY)
                .filter(|entry| current.get(&entry.key) != entry.value.as_ref())
                .filter(|entry| !is_dropped_setting(entry))
                // CDXC:SettingsSync 2026-12-30 WHY: a setting this version doesn't have (Work's
                // Columns view, removed that day) is never among `current`, so its entry looked
                // new and went to the app on every round. The entry itself stays, for the
                // computers that still have the setting.
                .filter(|entry| {
                    setting_of_sync_key(&entry.key)
                        .is_none_or(|setting| known_settings.contains(&setting))
                })
                .filter(|entry| !self.playbook_entry_ignored(entry, &current))
                .filter(|entry| !self.stale_shared_switch(entry))
                .filter(|entry| !self.waits_for_main(entry))
                // An extension's skill is never written from another computer
                // (lists_bridge.rs), so it is not logged as a change either.
                .filter(|entry| {
                    !super::lists_bridge::is_extension_skill_key(&entry.key, &extension_skills)
                })
                // Nor is the folder of a skill this computer can't send replaced by an older copy.
                .filter(|entry| !unsent_skills.contains(&entry.key))
                .map(|entry| {
                    (
                        entry.key.clone(),
                        entry.value.clone(),
                        entry.origin_name.clone(),
                    )
                })
                .collect();
            if wanted.is_empty() {
                continue;
            }
            log_incoming_instructions(&wanted);
            self.keep_items_before_following(prefix, &wanted, &current)?;
            self.write_category(prefix, &wanted, &mut patch)?;
        }
        Ok(patch)
    }

    /// Makes this computer say what `wanted` says for category `prefix`: what lives in gxserver is
    /// written here, the settings-file values go into `patch` for the app to save.
    pub(super) fn write_category(
        &mut self,
        prefix: &str,
        wanted: &[(String, Option<Value>, String)],
        patch: &mut Map<String, Value>,
    ) -> Result<(), DomainStateError> {
        if LIST_CATEGORIES.contains(&prefix) {
            self.write_list_values(prefix, wanted)?;
        }
        if prefix == SIDEBAR_ORGANIZATION {
            self.write_session_tags(wanted)?;
        }
        if prefix == BOOSTS_CATEGORY {
            self.write_boosts(wanted)?;
        }
        let mut playbook_all: Option<Option<&Value>> = None;
        let mut playbook_projects: Vec<(String, Option<&Value>)> = Vec::new();
        let (playbook_prefix, repos) = self.playbook_keys()?;
        for (key, value, _) in wanted {
            if let Some(setting) = setting_of_sync_key(key) {
                if let Some(value) = value
                    .clone()
                    .filter(|value| ghostex_gx_core::settings_patch_value_allowed(setting, value))
                {
                    patch.insert(setting.to_string(), value);
                }
            } else if key.starts_with(crate::achievements::SYNC_PREFIX) {
                crate::achievements::write_synced(self.db, &self.state.paths, key, value.as_ref())
                    .map_err(|error| DomainStateError {
                        code: "internalError",
                        message: format!("A badge could not be saved: {error}"),
                    })?;
            } else if let Some(family) = key.strip_prefix(MODEL_PIN_PREFIX) {
                crate::agent_model_pins::set_synced_default(family, value.as_ref());
            } else if key == PLAYBOOK_OVERRIDES {
                crate::coordinators::write_synced_playbook_overrides(self.db, value.as_ref())?;
            } else if key == SETUP_DEFAULTS {
                crate::coordinators::write_synced_setup_default(self.db, value.as_ref())?;
            } else if key == WORK_KINDS {
                crate::coordinators::write_synced_work_kinds(self.db, value.as_ref())?;
            } else if key == AUTOPILOT_KEY {
                super::autopilot_bridge::write_autopilot(self.state, value.as_ref());
            } else if key == FLOW_SEEN {
                crate::coordinators::write_synced_flow_page_seen(self.db, value.as_ref())?;
            } else if key == PLAYBOOK_ALL {
                playbook_all = Some(value.as_ref());
            } else if let Some(repo) = key.strip_prefix(playbook_prefix) {
                if let Some((project_id, _)) = repos.iter().find(|(_, known)| known == repo) {
                    playbook_projects.push((project_id.clone(), value.as_ref()));
                }
            }
        }
        if playbook_all.is_some() || !playbook_projects.is_empty() {
            crate::coordinators::write_synced_playbooks(self.db, playbook_all, &playbook_projects)?;
        }
        // What was written here is what this computer has now, not an edit made here.
        let (written, _) = self.category_values(prefix)?;
        let baseline = self
            .store
            .value_baselines
            .entry(prefix.to_string())
            .or_default();
        for (key, value) in written {
            if setting_of_sync_key(&key).is_none() {
                baseline.insert(key, value);
            }
        }
        Ok(())
    }
}
