//! Ghostex Flow's lanes between the user's computers: each saved fact is one synced key under
//! Sidebar organization (`spaces/flow/…`, gx-core `flow_lanes/sync.rs`), so it follows that switch
//! and needs none of its own.

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_core::flow_lanes::{
    flow_from_entries, flow_sync_edits, FlowDocument, FLOW_SYNC_PREFIX,
};
use ghostex_gx_core::settings_sync::{seed_hlc_since, SyncEntry};
use serde_json::Value;

use crate::domain::{DomainRepository, DomainStateError};
use crate::flow_lanes::{
    flow_on_in, forget_made_in, read_flow_document, tell_agents, tell_clients, write_flow_document,
};

use super::engine::{now_ms, Engine};

impl Engine<'_> {
    /// Takes the lanes' changes made here into the entries, then writes back what the entries say.
    /// Nothing happens while Flow is off here: the other computers' lanes only pass through, and
    /// turning Flow on again goes on from the last sync.
    ///
    /// CDXC:Islands 2026-12-23 WHY:
    /// What the last sync left is kept in a field of its own (`SyncStore::flow_baseline`), not in `value_baselines["spaces"]`. Someone who goes back to an older version runs a gxserver that compares that baseline with the values it knows; the lanes would look removed there, and it would delete them on every computer. It drops a field it doesn't know instead, and the next version starts over from the entries.
    pub(super) fn sync_flow_lanes(&mut self) -> Result<(), DomainStateError> {
        if !flow_on_in(self.settings()) || !self.enabled(FLOW_SYNC_PREFIX) {
            return Ok(());
        }
        let document = read_flow_document(self.db)?;
        self.export_flow_lanes(&document);
        self.import_flow_lanes()
    }

    fn export_flow_lanes(&mut self, document: &FlowDocument) {
        let baseline = self.store.flow_baseline.take();
        let first = baseline.is_none();
        let seed = seed_hlc_since(&self.server_id, now_ms());
        for (key, value) in flow_sync_edits(document, baseline.as_ref()) {
            if !first {
                self.edit(&key, value);
            } else if !self.store.entries.contains_key(&key) {
                // The first sync only fills in what no computer synced yet, as for Spaces.
                let entry = SyncEntry {
                    key: key.clone(),
                    value,
                    hlc: seed.clone(),
                    parent: None,
                    origin: self.server_id.clone(),
                    origin_name: self.name.clone(),
                };
                self.store.entries.insert(key, entry);
            }
        }
        self.store.flow_baseline = Some(document.values().clone());
    }

    fn import_flow_lanes(&mut self) -> Result<(), DomainStateError> {
        let synced = flow_from_entries(&self.store.entries).values().clone();
        let baseline = self.store.flow_baseline.take().unwrap_or_default();
        if synced != baseline {
            let _event_sequence = crate::server::lock_presentation_event_sequence(self.state)?;
            let before = read_flow_document(self.db)?;
            let mut document = before.clone();
            if follow(&mut document, &synced, &baseline) {
                write_flow_document(self.db, &document)?;
                crate::flow_agent::note_taken_out(self.db, &self.server_id, &before, &document)?;
                let keys = synced.keys().chain(baseline.keys());
                let changed = keys.filter(|key| synced.get(*key) != baseline.get(*key));
                forget_made_in(
                    &DomainRepository::new(self.db, &self.server_id),
                    &self.server_id,
                    changed.map(String::as_str),
                )?;
                tell_clients(self.state);
                tell_agents(&before, &document);
            }
        }
        self.store.flow_baseline = Some(synced);
        Ok(())
    }
}

/// Brings `document` from `baseline` to `synced`. A fact changed here since the baseline was read
/// stays; the next step sends it out as the newer edit it is.
fn follow(
    document: &mut FlowDocument,
    synced: &BTreeMap<String, Value>,
    baseline: &BTreeMap<String, Value>,
) -> bool {
    let keys: BTreeSet<&String> = synced.keys().chain(baseline.keys()).collect();
    let mut changed = false;
    for key in keys {
        let (now, before) = (synced.get(key), baseline.get(key));
        if now != before && document.values().get(key) == before {
            document.set(key, now.cloned());
            changed = true;
        }
    }
    changed
}
