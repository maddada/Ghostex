//! The primary computer on this computer (rules: gx-core settings_sync `primary.rs`): whether a
//! key syncs while one is set, taking over when this computer becomes it, and its change winning a
//! conflict.
//!
//! CDXC:SettingsSync 2026-12-05 WHY:
//! Everything stays newest-edit-wins, so computers and phones with an older Ghostex take the primary's values as ordinary synced changes (Q489). Two things make the primary's settings the ones every computer has: when a computer becomes the primary it writes all its values of the categories that follow it again as new edits that saw every earlier one (so they replace what the others had without a "changed on" note), and when the primary finds that another computer changed a setting it had also changed meanwhile (the change that won here was made apart from its own), it writes its own value again as a newer edit (Q488); either way no note is shown (Q491). A single setting the primary doesn't have (a model pin, a playbook of a project it has) is taken over as a deletion, while lists kept item by item (Spaces, agents, skills, accounts, Session Tags) are merged, not replaced. Only the primary seeds the shared Sync switches, and a switch written before the current pick (a previous primary's) is never followed, so a pick made while the primary is offline changes nothing until the primary takes over. The settings that always sync (the memory guard, the sign-ins choice and the like) keep today's rules: the primary never forces its Allow over another computer's Don't allow.

use std::collections::BTreeMap;

use ghostex_gx_core::settings_sync::{
    category_follows, is_seed_hlc, key_category, merge_entries, next_hlc, primary_of,
    shared_switch_is_current, Primary, SyncConflict, SyncEntry, ALWAYS_CATEGORY, GROUP_CATEGORY,
    PRIMARY_CATEGORY, SYNC_CATEGORIES,
};
use serde_json::Value;

use super::engine::{now_ms, Engine};

/// Keys the primary's rules leave alone: the group's own and the settings that always sync.
fn outside_primary_rules(key: &str) -> bool {
    matches!(key_category(key), GROUP_CATEGORY | ALWAYS_CATEGORY)
}

/// Whether a key of category `prefix` syncs given `entries` (the primary and the shared switches)
/// and this computer's settings file.
pub(super) fn syncs_with(
    prefix: &str,
    entries: &BTreeMap<String, SyncEntry>,
    settings: Option<&Value>,
) -> bool {
    match prefix {
        GROUP_CATEGORY | ALWAYS_CATEGORY => true,
        PRIMARY_CATEGORY => primary_of(entries).is_some(),
        prefix => SYNC_CATEGORIES
            .iter()
            .find(|category| category.prefix == prefix)
            .is_some_and(|category| category_follows(category, entries, settings)),
    }
}

impl Engine<'_> {
    /// The primary computer, while one is set.
    pub(super) fn primary(&self) -> Option<Primary> {
        primary_of(&self.store.entries)
    }

    pub(super) fn is_primary(&self) -> bool {
        self.primary()
            .is_some_and(|primary| primary.server_id == self.server_id)
    }

    /// A settings row that no computer chose yet for everyone: another computer only filled it in
    /// from its own (`seed_hlc`) before the main computer wrote its value.
    ///
    /// CDXC:SettingsSync 2026-12-28 WHY: with the main computer off, a switch turned on elsewhere made every other computer take the settings of whichever one synced first, then the main computer's once it was back. They keep their own until it writes. Shortcuts are left out: a main computer on another system never writes this system's.
    pub(super) fn waits_for_main(&self, entry: &SyncEntry) -> bool {
        self.primary()
            .is_some_and(|primary| entry.origin != primary.server_id)
            && !self.is_primary()
            && entry.origin != self.server_id
            && ghostex_gx_core::settings_sync::is_seed_hlc(&entry.hlc)
            && ghostex_gx_core::settings_sync::setting_of_sync_key(&entry.key).is_some()
            && !matches!(key_category(&entry.key), ALWAYS_CATEGORY | "keybindings")
    }

    /// Keeps only the incoming entries that sync here, deciding by the primary and the shared
    /// switches as they will be once this merge is done, so a primary picked elsewhere brings
    /// what follows it in the same exchange.
    pub(super) fn incoming_that_syncs(&self, incoming: Vec<SyncEntry>) -> Vec<SyncEntry> {
        let mut deciding: BTreeMap<String, SyncEntry> = self
            .store
            .entries
            .iter()
            .filter(|(key, _)| matches!(key_category(key), GROUP_CATEGORY | PRIMARY_CATEGORY))
            .map(|(key, entry)| (key.clone(), entry.clone()))
            .collect();
        merge_entries(
            &mut deciding,
            incoming
                .iter()
                .filter(|entry| {
                    matches!(key_category(&entry.key), GROUP_CATEGORY | PRIMARY_CATEGORY)
                })
                .cloned(),
        );
        incoming
            .into_iter()
            .filter(|entry| !super::categories::is_permission_setting(&entry.key))
            .filter(|entry| syncs_with(key_category(&entry.key), &deciding, self.settings()))
            .collect()
    }

    /// When this computer has just become the primary (the pick it took over for is not the
    /// current one), every value category starts over here, so `export_values` takes over each
    /// one ([`Self::take_over`]).
    pub(super) fn take_over_when_picked(&mut self) {
        let pick = self
            .store
            .entries
            .get(ghostex_gx_core::settings_sync::PRIMARY_KEY)
            .map(|entry| entry.hlc.clone());
        if !self.is_primary() || self.store.primary_taken == pick {
            return;
        }
        // The settings that always sync keep today's rules (and an edit not yet exported here).
        self.store
            .value_baselines
            .retain(|prefix, _| prefix == ALWAYS_CATEGORY);
        self.store.primary_taken = pick;
        // This computer's settings are everyone's now, so the next time it follows another one
        // its copy starts over (follow_main.rs).
        if let Some(copy) = &mut self.store.follow_backup {
            copy.closed = true;
        }
    }

    /// Whether `export_values` takes category `prefix` over instead of seeding it: on the primary,
    /// for every category but the ones that always sync.
    pub(super) fn takes_over(&self, prefix: &str) -> bool {
        prefix != ALWAYS_CATEGORY && self.is_primary()
    }

    /// Writes `value` (`None`: the primary doesn't have it) as the primary's: a new edit that saw
    /// every earlier one, so it replaces what any computer had without a conflict note there.
    pub(super) fn take_over(&mut self, key: &str, value: Option<Value>) {
        let stamp = next_hlc(self.store.clock.as_deref(), now_ms(), &self.server_id);
        self.store.clock = Some(stamp.clone());
        self.store.entries.insert(
            key.to_string(),
            SyncEntry {
                key: key.to_string(),
                value,
                hlc: stamp.clone(),
                parent: Some(stamp),
                origin: self.server_id.clone(),
                origin_name: self.name.clone(),
            },
        );
    }

    /// The primary wins a change made apart, with no note either way (Q491): on the primary, a
    /// change of its own that lost to one another computer made without seeing it is written again
    /// as a newer edit; a conflict the primary's change won, or lost and puts back, is no news on
    /// any computer. Returns the conflicts still worth a note (two other computers' changes).
    pub(super) fn settle_for_primary(&mut self, conflicts: Vec<SyncConflict>) -> Vec<SyncConflict> {
        let Some(primary) = self.primary() else {
            return conflicts;
        };
        let mut kept = Vec::new();
        for conflict in conflicts {
            let key = conflict.lost.key.clone();
            if outside_primary_rules(&key) {
                kept.push(conflict);
                continue;
            }
            if conflict.lost.origin != primary.server_id {
                if conflict.kept.origin != primary.server_id {
                    kept.push(conflict);
                }
                continue;
            }
            let still_lost = self
                .store
                .entries
                .get(&key)
                .is_some_and(|current| current.hlc == conflict.kept.hlc);
            if self.is_primary() && still_lost && !is_seed_hlc(&conflict.lost.hlc) {
                self.edit(&key, conflict.lost.value.clone());
            }
        }
        kept
    }

    /// A shared Sync switch written before the current pick (a previous primary's, or one a
    /// computer wrote before any primary): never followed or applied here.
    pub(super) fn stale_shared_switch(&self, entry: &SyncEntry) -> bool {
        key_category(&entry.key) == PRIMARY_CATEGORY
            && !shared_switch_is_current(&self.store.entries, entry)
    }
}
