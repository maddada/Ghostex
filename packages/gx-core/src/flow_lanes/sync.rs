//! The lanes as settings sync carries them: one synced key per fact, under Sidebar organization
//! (`spaces/flow/<key>`), so the newest write of a key wins and a removal spreads, as for Spaces.
//! A computer or phone on an older version passes the keys on without reading them.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::settings_sync::SyncEntry;

use super::document::FlowDocument;

/// The document's keys under settings sync's Sidebar organization category.
pub const FLOW_SYNC_PREFIX: &str = "spaces/flow/";

/// What changed here since the last sync left the document as `before`, by synced key. Without a
/// `before` this is the first sync, and everything saved here is listed.
pub fn flow_sync_edits(
    document: &FlowDocument,
    before: Option<&BTreeMap<String, Value>>,
) -> Vec<(String, Option<Value>)> {
    let now = document.values();
    let changed = now
        .iter()
        .filter(|(key, value)| before.and_then(|before| before.get(*key)) != Some(value))
        .map(|(key, value)| (key, Some(value.clone())));
    let gone = before
        .into_iter()
        .flat_map(BTreeMap::keys)
        .filter(|key| !now.contains_key(*key))
        .map(|key| (key, None));
    changed
        .chain(gone)
        .map(|(key, value)| (format!("{FLOW_SYNC_PREFIX}{key}"), value))
        .collect()
}

/// The document the synced entries say, once this computer's own edits are among them.
pub fn flow_from_entries(entries: &BTreeMap<String, SyncEntry>) -> FlowDocument {
    let mut document = FlowDocument::default();
    for (key, entry) in entries.range(FLOW_SYNC_PREFIX.to_string()..) {
        let Some(key) = key.strip_prefix(FLOW_SYNC_PREFIX) else {
            break;
        };
        document.set(key, entry.value.clone());
    }
    document
}
