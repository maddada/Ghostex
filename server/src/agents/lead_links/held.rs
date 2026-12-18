//! Persisted held intermediate worker reports for Lead sessions.
//!
//! Uses its own SQLite `metadata` key (`leads.heldReports.v1`) and write-version guard so it
//! never collides with `coordinators/held_reports.rs` (`coordinators.heldReports.v1`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use rusqlite::Connection;
use serde_json::{Map, Value};

use super::records::{read_json_metadata, write_json_metadata};
use crate::coordinators::{in_write_transaction, HeldThreadReport, SessionKey};
use crate::domain::DomainStateError;

const LEAD_HELD_REPORTS_METADATA_KEY: &str = "leads.heldReports.v1";

fn last_saved_version() -> &'static Mutex<u64> {
    static VERSION: OnceLock<Mutex<u64>> = OnceLock::new();
    VERSION.get_or_init(|| Mutex::new(0))
}

pub fn load_lead_held_reports(db: &Connection) -> HashMap<SessionKey, Vec<HeldThreadReport>> {
    let mut out: HashMap<SessionKey, Vec<HeldThreadReport>> = HashMap::new();
    let Ok(Some(Value::Object(map))) = read_json_metadata(db, LEAD_HELD_REPORTS_METADATA_KEY)
    else {
        return out;
    };
    for (raw_key, val) in map {
        let Some((pid, sid)) = raw_key.split_once(':') else {
            continue;
        };
        let Ok(reports) = serde_json::from_value::<Vec<HeldThreadReport>>(val) else {
            continue;
        };
        if !reports.is_empty() {
            out.insert((pid.to_string(), sid.to_string()), reports);
        }
    }
    out
}

pub fn save_lead_held_reports_versioned(
    db: &Connection,
    held: &HashMap<SessionKey, Vec<HeldThreadReport>>,
    version: u64,
) -> Result<(), DomainStateError> {
    let mut guard = last_saved_version()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if version < *guard {
        return Ok(());
    }
    let mut map = Map::new();
    for ((pid, sid), reports) in held {
        if reports.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::to_value(reports) {
            map.insert(format!("{pid}:{sid}"), val);
        }
    }
    in_write_transaction(db, |db| {
        write_json_metadata(db, LEAD_HELD_REPORTS_METADATA_KEY, &Value::Object(map))
    })?;
    *guard = version;
    Ok(())
}
