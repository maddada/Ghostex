//! The coordinator setup: which agent, model and effort threads get for each kind of work, what
//! happens when usage runs low, and which computers threads may run on. One setup every coordinator
//! shares, set in Settings > Coordinators (coordinators/settings.rs) and kept here as
//! `coordinatorSetupDefault` and `coordinatorWorkKinds/v1`, synced separately
//! (settings_sync/categories.rs). Also the coordinator flow page Ghostex ships
//! (`coordinator_flow.html`).
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q401, Q403): the setup lives in a Coordinators page in Settings, one setup for every coordinator; one differs only when the user says so, as a note on that coordinator. Supersedes the 2026-11-26 decision (an interview as a Live page, stored as the user's default and in each coordinator's memory, "No Settings page"). `/api/readCoordinatorSetup` and `/api/setCoordinatorSetup` still answer older clients and the settings sync.
//! SEE-ALSO: server/src/coordinators/settings.rs (the page and the migration), server/src/settings_sync/categories.rs (the synced key).

use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::records::{now_iso, sql_error};
use crate::domain::DomainStateError;

/// Where gxserver keeps the user's default setup.
const DEFAULT_KEY: &str = "coordinatorSetupDefault";

/// Every memory note of a coordinator's setup starts with this; a save replaces them as a set.
pub const SETUP_NOTE_PREFIX: &str = "Setup:";

/// The setup's JSON shape; a newer shape gets a new number.
pub const SETUP_VERSION: u64 = 1;

/// Older computers reject a larger default and stop the whole settings exchange.
const SETUP_MAX_BYTES: usize = 16 * 1024;
const WORK_KEY: &str = "coordinatorWorkKinds/v1";
const WORK_MAX_BYTES: usize = 64 * 1024;
const WORK_FIELDS: [&str; 2] = ["kinds", "kindOptions"];

pub const COORDINATOR_SETUP_ENDPOINTS: &[&str] =
    &["/api/readCoordinatorSetup", "/api/setCoordinatorSetup"];

/// The coordinator flow page, built into Ghostex: what working with a coordinator looks like and
/// why. Its screenshots load over https from the repository's README images
/// (media/readme/coordinator/), so they show once that folder is on the main branch; offline each
/// keeps its frame and its words.
///
/// CDXC:Coordinators 2026-11-26 DECISION:
/// The user asked for a page "about the philosophy of coordinators and why it beats managing threads by hand. Focus on the benefits", recommended shipped "as a ready-made page bundled with Ghostex ... so every coordinator shows the same polished page instantly and spends no tokens building it", with its screenshots loading "over https from the repo's README images on GitHub ... NOT bundled", alt text on every image and a quiet frame instead of a broken picture offline, all three screenshot sets kept. The user later removed the How to use pill that also opened it: "no need for this pill now that we have this ux, just remove it". Since 2026-12-04 (Q405) it is a link on Settings > Coordinators and `ghostex coordinator setup explain` shows it only when the user asks, never pushed into Needs you.
pub const COORDINATOR_FLOW_PAGE_HTML: &str = include_str!("coordinator_flow.html");

pub(super) fn read_part(db: &Connection, key: &str) -> Result<Option<Value>, DomainStateError> {
    let text = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(sql_error)?;
    text.map(|text| {
        serde_json::from_str::<Map<String, Value>>(&text)
            .map(Value::Object)
            .map_err(|_| {
                DomainStateError::bad_request("Could not read the saved coordinator setup.")
            })
    })
    .transpose()
}

fn write_part(
    db: &Connection,
    key: &str,
    value: Option<&Value>,
    limit: usize,
) -> Result<(), DomainStateError> {
    if let Some(value) = value {
        if !value.is_object() {
            return Err(DomainStateError::bad_request("A setup is a JSON object."));
        }
        if value.to_string().len() > limit {
            return Err(DomainStateError::bad_request(
                "This setup is too long to save.",
            ));
        }
        super::playbook::write_metadata(db, key, value)?;
    } else {
        db.execute("DELETE FROM metadata WHERE key = ?1", [key])
            .map_err(sql_error)?;
    }
    Ok(())
}

/// Keep the old document readable by computers that rebuild it on every edit.
fn take_work(setup: &mut Value) -> Option<Value> {
    let setup = setup.as_object_mut()?;
    let fields: Map<_, _> = WORK_FIELDS
        .into_iter()
        .filter_map(|key| setup.remove(key).map(|value| (key.to_string(), value)))
        .collect();
    (!fields.is_empty()).then_some(Value::Object(fields))
}

pub fn setup_default(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    let mut setup = read_part(db, DEFAULT_KEY)?;
    if let Some(work) = read_part(db, WORK_KEY)? {
        let base = setup.get_or_insert_with(|| json!({}));
        for key in WORK_FIELDS {
            if let Some(value) = work.get(key) {
                base[key] = value.clone();
            }
        }
    }
    Ok(setup)
}

/// A complete save from the current editor, including removal of the last kind or option.
pub fn set_setup_default(db: &Connection, value: Option<&Value>) -> Result<(), DomainStateError> {
    let mut base = value.cloned();
    let work = base.as_mut().and_then(take_work);
    super::playbook::in_write_transaction(db, |db| {
        write_part(db, DEFAULT_KEY, base.as_ref(), SETUP_MAX_BYTES)?;
        write_part(db, WORK_KEY, work.as_ref(), WORK_MAX_BYTES)
    })
}

pub fn synced_setup_default(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    let mut base = read_part(db, DEFAULT_KEY)?;
    if let Some(value) = &mut base {
        take_work(value);
    }
    Ok(base)
}

pub fn synced_work_kinds(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    read_part(db, WORK_KEY)
}

/// The original key only ever replaces its own part. Older computers have no work key.
pub fn write_synced_setup_default(
    db: &Connection,
    value: Option<&Value>,
) -> Result<(), DomainStateError> {
    let mut base = value.cloned();
    if let Some(value) = &mut base {
        take_work(value);
    }
    write_part(db, DEFAULT_KEY, base.as_ref(), SETUP_MAX_BYTES)
}

pub fn write_synced_work_kinds(
    db: &Connection,
    value: Option<&Value>,
) -> Result<(), DomainStateError> {
    write_part(db, WORK_KEY, value, WORK_MAX_BYTES)
}

/// Where gxserver keeps when the user marked the coordinator flow page seen.
const FLOW_SEEN_KEY: &str = "coordinatorFlowPageSeenAt";

/// When the user marked the coordinator flow page seen (an RFC 3339 time), `None` before.
///
/// CDXC:Coordinators 2026-11-26 DECISION:
/// The user, of the flow page a coordinator sends after its setup is saved: "Once the user marks it seen, no future coordinator sends it again (remember that globally, synced, like the setup default)". Set when a page published from the flow page's file comes back seen (visual_pages/answers.rs), synced as `coordinator/setup/flowSeen`.
pub fn flow_page_seen(db: &Connection) -> Result<Option<String>, DomainStateError> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [FLOW_SEEN_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(sql_error)
}

/// Records that the user marked the flow page seen (kept at its first time), or forgets it.
pub fn set_flow_page_seen(db: &Connection, at: Option<&str>) -> Result<(), DomainStateError> {
    match at {
        Some(at) => {
            db.execute(
                r#"
                INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
                ON CONFLICT(key) DO NOTHING
                "#,
                rusqlite::params![FLOW_SEEN_KEY, at, now_iso()],
            )
            .map_err(sql_error)?;
        }
        None => {
            db.execute("DELETE FROM metadata WHERE key = ?1", [FLOW_SEEN_KEY])
                .map_err(sql_error)?;
        }
    }
    Ok(())
}

/// The flag as settings sync carries it: `{ "seenAt": "<time>" }`.
pub fn synced_flow_page_seen(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    Ok(flow_page_seen(db)?.map(|at| json!({ "seenAt": at })))
}

/// The flag settings sync brought from another computer. Seen stays seen: a removal is ignored.
pub fn write_synced_flow_page_seen(
    db: &Connection,
    value: Option<&Value>,
) -> Result<(), DomainStateError> {
    match value.and_then(|value| value["seenAt"].as_str()) {
        Some(at) => set_flow_page_seen(db, Some(at)),
        None => Ok(()),
    }
}

/// `/api/readCoordinatorSetup` `{}` answers `{ default, flowPageSeen }` (`default` is `null`
/// before the first interview); `/api/setCoordinatorSetup` `{ default }` saves it (`null` removes
/// it) and answers the same.
pub fn handle_coordinator_setup_endpoint(
    endpoint_path: &str,
    db: &Connection,
    params: &Map<String, Value>,
    own: bool,
) -> Result<Value, DomainStateError> {
    if endpoint_path == "/api/setCoordinatorSetup" {
        let mut value = params
            .get("default")
            .filter(|value| !value.is_null())
            .cloned();
        // An agent may save the setup (an older CLI does), never the rules that hold it
        // (settings.rs `apply_change`): what the user chose stays in it.
        if !own {
            let saved = setup_default(db)?.unwrap_or_default();
            for key in crate::free_computers::rules::SETUP_KEYS {
                match (saved.get(key), &mut value) {
                    (Some(kept), Some(new)) if new.is_object() => new[key] = kept.clone(),
                    (Some(kept), None) => value = Some(serde_json::json!({ (key): kept })),
                    (None, Some(new)) => {
                        new.as_object_mut().map(|new| new.remove(key));
                    }
                    _ => {}
                }
            }
        }
        // A legacy client can replace the old fields without knowing about kinds. A null
        // default is an explicit reset. The current editor saves the complete setup directly.
        if let Some(new) = value.as_mut().filter(|v| v.is_object()) {
            if let Some(saved) = synced_work_kinds(db)? {
                for key in WORK_FIELDS {
                    if new.get(key).is_none() && saved.get(key).is_some() {
                        new[key] = saved[key].clone();
                    }
                }
            }
        }
        set_setup_default(db, value.as_ref())?;
    }
    Ok(json!({
        "default": setup_default(db)?,
        "flowPageSeen": flow_page_seen(db)?.is_some(),
    }))
}

/// The file `ghostex coordinator setup explain` writes the flow page to and shows from, under
/// gxserver's state folder; a page published from it coming back seen sets `flow_page_seen`.
pub fn coordinator_flow_page_file(gxserver_state_dir: &Path) -> std::path::PathBuf {
    gxserver_state_dir
        .join("coordinator-setup")
        .join("coordinator-flow.html")
}

/// The page's own `<title>`.
pub fn flow_page_title() -> String {
    COORDINATOR_FLOW_PAGE_HTML
        .split_once("<title>")
        .and_then(|(_, rest)| rest.split_once("</title>"))
        .map(|(title, _)| title.trim().to_string())
        .unwrap_or_else(|| "How coordinators work".to_string())
}

/// Whether a coordinator's memory holds its setup.
pub fn has_setup_notes(memory: &Value) -> bool {
    memory.as_array().is_some_and(|notes| {
        notes.iter().any(|note| {
            note.get("text")
                .and_then(Value::as_str)
                .or_else(|| note.as_str())
                .is_some_and(|text| text.trim_start().starts_with(SETUP_NOTE_PREFIX))
        })
    })
}
