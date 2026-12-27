//! The place Manual session order starts from on this computer, worked out once at gxserver start.
//!
//! CDXC:Sidebar 2026-12-25 DECISION:
//! User (order pick, "Make it work as Settings says"): "Chats stay where you put them, from the first start, also without the app." Settings names Manual as the default Session order, but the browser drew Recent until the desktop app had run once. gxserver now does what the app did on its first run, so the browser, the phone and the CLI draw Manual from the first start. Someone who picked another order keeps it.
//!
//! CDXC:Sidebar 2026-12-25 WHY:
//! While no Session order is saved, every project's rows are numbered once in the order Recent drew them (gx-core `plan_manual_order_seed`, the app's own rule), before any request is served, and `capabilities.manualSessionOrder` tells every client that an unsaved order is Manual here. The marker is a metadata row and not the setting itself: the app is the settings file's one writer, and a file made here would stop a new user from reading as new. Numbering again would undo a drag, so the marker stays for good.
//! SEE-ALSO: apps/desktop/src/app/gx_store/manual_order_seed.rs, apps/gpui-web/src/app/gx_store/sidebar_list.rs, server/src/ghostex_cli/sessions/mobile_summary.rs.

use ghostex_gx_core::protocol::PresentationSnapshot;
use ghostex_gx_core::{
    plan_manual_order_seed, ConnectionUpdate, Core, Event, MachineId, ProjectSessionOrder,
    SessionSortMode, SidebarInputs, SidebarSettings, SidebarViewModel,
    PROJECT_SESSION_ORDER_SETTING_KEY,
};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::{sql_error, DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;

/// Set once this computer's rows were numbered for Manual.
const NUMBERED_KEY: &str = "manualSessionOrderNumbered";

/// Whether an unsaved Session order is Manual on this computer.
pub(crate) fn manual_order_ready(db: &Connection) -> Result<bool, DomainStateError> {
    crate::agents::read_metadata_value(db, NUMBERED_KEY).map(|value| value.is_some())
}

/// Numbers every project's rows as Recent draws them, once, unless a Session order is saved.
pub(crate) fn number_sessions_at_startup(
    paths: &GxserverPaths,
    db: &Connection,
    server_id: &str,
) -> Result<(), DomainStateError> {
    if manual_order_ready(db)? {
        return Ok(());
    }
    let settings = crate::shared_settings_file::read_shared_settings(paths)
        .unwrap_or_else(|| Value::Object(Default::default()));
    if settings
        .get(PROJECT_SESSION_ORDER_SETTING_KEY)
        .and_then(Value::as_str)
        .is_some()
    {
        return Ok(());
    }
    crate::coordinators::in_write_transaction(db, |db| {
        let repository = DomainRepository::new(db, server_id);
        let sessions = repository.list_presentation_sessions()?;
        if !sessions.is_empty() {
            let snapshot = crate::presentation::read_presentation_snapshot(
                db, server_id, None, false, false, sessions,
            )?;
            for (project_id, session_ids) in recent_order(&settings, server_id, snapshot)? {
                let params = json!({ "projectId": project_id, "sessionIds": session_ids });
                let params = params.as_object().cloned().unwrap_or_default();
                repository.update_session_order_in_transaction(&params, |_, _| Ok(()))?;
            }
            crate::presentation::increment_presentation_revision(db)?;
        }
        db.execute(
            "INSERT OR IGNORE INTO metadata (key, value, updatedAt) VALUES (?1, 'true', ?2)",
            rusqlite::params![NUMBERED_KEY, crate::domain::now_iso()],
        )
        .map_err(sql_error)?;
        Ok(())
    })
}

/// Each project's unpinned sessions in the order the Project sidebar draws them under Recent.
fn recent_order(
    settings: &Value,
    server_id: &str,
    snapshot: Value,
) -> Result<Vec<(String, Vec<String>)>, DomainStateError> {
    let mut snapshot = PresentationSnapshot::deserialize(&snapshot)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    // Every project, not one workspace's.
    snapshot.sidebar_workspaces = None;
    let now_ms = u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or_default();
    let mut core = Core::new();
    core.handle_batch(
        [
            Event::SnapshotRead {
                machine: MachineId::Local,
                server_id: server_id.to_string(),
                snapshot: Box::new(snapshot),
            },
            Event::Connection {
                machine: MachineId::Local,
                update: ConnectionUpdate::Live,
            },
        ],
        now_ms,
    );
    let mut inputs = SidebarInputs::default();
    inputs.settings = SidebarSettings::from_settings_json(settings, SessionSortMode::LastActivity);
    inputs.settings.project_session_order = ProjectSessionOrder::Recent;
    inputs.settings.sort_mode = SessionSortMode::LastActivity;
    // Every project's rows, whatever Space or sidebar this computer shows.
    inputs.settings.sidebar_spaces_enabled = false;
    inputs.settings.unified_sidebar = false;
    let mut model = SidebarViewModel::default();
    model.update(&core, &inputs, &Default::default(), now_ms);
    Ok(plan_manual_order_seed(&core, &model)
        .into_iter()
        .map(|(project, session_ids)| (project.project_id, session_ids))
        .collect())
}
