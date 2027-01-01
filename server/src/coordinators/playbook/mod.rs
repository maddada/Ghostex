//! The orchestrator playbook in effect: the playbook Ghostex ships (role.rs `coordinator_playbook`),
//! followed by the user's playbook overrides (one text for every coordinator). `ghostex
//! orchestrator guide` prints it, and `ghostex orchestrator status` says when it changed since the
//! orchestrator last read it.
//!
//! Until 2026-11-07 the user edited full copies of the playbook, for all projects or for one
//! project (whose copy also covers its worktrees). A copy saved then stays in effect until the user
//! moves to Ghostex's playbook (`retireOldCopies`), which saves each copy as a Markdown file first;
//! no new copy can be saved.
//!
//! CDXC:Coordinators 2026-11-07 DECISION:
//! User: "Too complex man. Not many people will adjust this. Let us actually make people override parts of the original playbook, not edit it ok? So they have a section for overriding any part of the playbook so this way updates still work". One overrides text for every coordinator replaces the full-copy editor (role.rs `coordinator_guide_for` puts it last, ranked above the playbook). Migration: a copy saved before keeps working until the user switches, so no coordinator changes how it works without the user knowing; the editors say a copy is still in use and switching saves it as a file, so nothing the user wrote is lost.
//!
//! CDXC:Coordinators 2026-10-19 DECISION:
//! User: "ok i want to have a button to click on to set the orchestrator prompt and i want to be able to set a different orchestrator prompt for a specific project too (the orchestrator prompt that gets overriden for a project should apply for all it's worktrees too please)". Q310 "Edit the playbook itself": the editor shows the full playbook, changeable for all projects or for one project and its worktrees, and Reset to Default goes back to the playbook Ghostex ships (for a project, to the all-projects one). Q311 "Yes, existing ones too": orchestrators that already exist take an edited playbook at their next guide read. Q312 "Replace them with the playbook editor": the default standing instructions built first are gone; the same buttons (Settings > Chat, Settings > Projects, the New Orchestrator dialog) edit the playbook, and each orchestrator's own Goal & Instructions stay as they are. Also asked: Reset to Default needs a confirming second click and is disabled while the text matches its default, saving text equal to the default stores no edited copy, and an on/off switch turns an edited copy off without losing it.
//! SEE-ALSO: server/src/coordinators/role.rs (`coordinator_guide`, the shipped playbook), server/src/ghostex_cli/coordinator/playbook.rs (the CLI verbs), apps/desktop/src/app/window/settings_modal/tabs/orchestrator_playbook.rs and apps/desktop/src/app/window/new_coordinator_modal.rs (the editors), gx-chat-core `COORDINATOR_GUIDE_LINE` (the first line that sends the coordinator to the guide), server/src/coordinators/playbook.md (the playbook the guide prints).

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::records::{now_iso, sql_error, SessionKey};
use super::role::{coordinator_guide_for_version, coordinator_playbook};
use super::{
    control, customize, guide_changes, project_checks, records, role, v2_rollout, versions,
};
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;

mod edit;
mod endpoint;
mod guide;
mod guide_reads;
mod old_copies;
mod resolve;
mod sections;
mod self_work;
mod stored;
mod synced;

use edit::*;
pub use endpoint::*;
pub(super) use guide::*;
pub use guide_reads::*;
use old_copies::*;
pub use resolve::*;
use sections::*;
pub use self_work::*;
pub use stored::*;
pub use synced::*;
