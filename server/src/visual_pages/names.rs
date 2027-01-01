//! The published pages by name, for the search (`search_names.rs`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use serde_json::{json, Value};

use super::store::{is_page_id, read_record_uncached, visual_pages_dir};

struct Named {
    written: Option<SystemTime>,
    created_at: String,
    /// `None` for a page a newer one replaced.
    row: Option<Value>,
}

/// Every page that opens and was not replaced, newest first: id, title, when it was published and
/// the chat that did. A record is read again only when its file changed.
pub(crate) fn page_names(gxserver_state_dir: &Path) -> Vec<Value> {
    static NAMED: Mutex<Option<HashMap<String, Named>>> = Mutex::new(None);
    let mut kept = NAMED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut before = kept.take().unwrap_or_default();
    let mut now = HashMap::with_capacity(before.len());
    let entries = std::fs::read_dir(visual_pages_dir(gxserver_state_dir));
    for entry in entries.into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .filter(|id| is_page_id(id))
        else {
            continue;
        };
        let written = entry.metadata().and_then(|file| file.modified()).ok();
        let named = before
            .remove(id)
            .filter(|named| written.is_some() && named.written == written)
            .or_else(|| {
                let record = read_record_uncached(gxserver_state_dir, id)?;
                let text = |key: &str| record[key].as_str().unwrap_or_default().trim().to_string();
                let created_at = text("createdAt");
                let shown = record["retiredAt"].is_null() && !text("title").is_empty();
                Some(Named {
                    written,
                    row: shown.then(|| json!([id, text("title"), created_at, text("sessionRef")])),
                    created_at,
                })
            });
        if let Some(named) = named {
            now.insert(id.to_string(), named);
        }
    }
    let mut shown: Vec<&Named> = now.values().filter(|named| named.row.is_some()).collect();
    shown.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let rows = shown
        .into_iter()
        .filter_map(|named| named.row.clone())
        .collect();
    *kept = Some(now);
    rows
}
