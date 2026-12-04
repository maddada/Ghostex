//! The primary computer on this computer (rules: gx-core settings_sync `primary.rs`): whether a
//! key syncs while one is set, taking over when this computer becomes it, and its change winning a
//! conflict.
//!
//! CDXC:SettingsSync 2026-12-05 WHY:
//! Everything stays newest-edit-wins, so computers and phones with an older Ghostex take the primary's values as ordinary synced changes (Q489). Two things make the primary's settings the ones every computer has: when a computer becomes the primary it writes all its values of the categories that follow it again as new edits that saw every earlier one (so they replace what the others had without a "changed on" note), and when the primary finds that another computer changed a setting it had also changed meanwhile (the change that won here was made apart from its own), it writes its own value again as a newer edit (Q488). The settings that always sync (the memory guard, the sign-ins choice and the like) keep today's rules: the primary never forces its Allow over another computer's Don't allow.

use std::collections::BTreeMap;

use ghostex_gx_core::settings_sync::{
    category_follows, is_seed_hlc, key_category, merge_entries, next_hlc, primary_of, Primary,
    SyncConflict, SyncEntry, ALWAYS_CATEGORY, GROUP_CATEGORY, PRIMARY_CATEGORY, SYNC_CATEGORIES,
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
        self.store.value_baselines.clear();
        self.store.primary_taken = pick;
    }

    /// Whether `export_values` takes category `prefix` over instead of seeding it: on the primary,
    /// for every category but the ones that always sync.
    pub(super) fn takes_over(&self, prefix: &str) -> bool {
        prefix != ALWAYS_CATEGORY && self.is_primary()
    }

    /// Writes `value` as the primary's: a new edit that saw every earlier one, so it replaces what
    /// any computer had without a conflict note there.
    pub(super) fn take_over(&mut self, key: &str, value: &Value) {
        let stamp = next_hlc(self.store.clock.as_deref(), now_ms(), &self.server_id);
        self.store.clock = Some(stamp.clone());
        self.store.entries.insert(
            key.to_string(),
            SyncEntry {
                key: key.to_string(),
                value: Some(value.clone()),
                hlc: stamp.clone(),
                parent: Some(stamp),
                origin: self.server_id.clone(),
                origin_name: self.name.clone(),
            },
        );
    }

    /// The primary wins a change made apart: on the primary, a change of its own that lost to
    /// one another computer made without seeing it is written again as a newer edit; elsewhere, a
    /// conflict the primary's change lost is no news, since the primary puts it back. Returns the
    /// conflicts still worth a note.
    pub(super) fn settle_for_primary(&mut self, conflicts: Vec<SyncConflict>) -> Vec<SyncConflict> {
        let Some(primary) = self.primary() else {
            return conflicts;
        };
        let mut kept = Vec::new();
        for conflict in conflicts {
            let key = conflict.lost.key.clone();
            if outside_primary_rules(&key) || conflict.lost.origin != primary.server_id {
                kept.push(conflict);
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
}
