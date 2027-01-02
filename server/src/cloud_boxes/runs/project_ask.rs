//! The question for a project's first box, which `project.rs` words: how long it waits, and what its
//! answer does. gxserver allows the project itself at the owner's click, so the yes holds when the
//! command that asked has ended meanwhile.
//!
//! CDXC:CloudBoxes 2026-12-26 DECISION:
//! User, of the "Raise the cloud box limit?" card: "This card has to be in my inbox […] But it has to be a blocker so I can notice it, and it gets a notification on my phone." Their words were about this kind of card, so a project's first box asks the same way (server/src/owner_asks/). It isn't about one day, so unlike the limit's it doesn't end at midnight. A muted project's asks reach nobody (CDXC:Mute in server/src/inbox_list/mutes.rs).

use ghostex_gx_protocol::approval::ApprovalRequest;
use serde_json::json;

use super::project::Project;
use super::store::{self, now_ms, Answer};
use crate::paths::GxserverPaths;
use crate::security::{ActionRequest, SecurityState};

/// What gxserver keeps with the request.
const RESUME: &str = "cloudProject";
/// A question whose agents are gone ends before this (owner_asks/sync.rs).
const WAITS_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Until when nobody may ask about the project behind it again, in ms.
const REFUSED_UNTIL: &str = "projectRefusedUntilMs:";
const AFTER_A_NO_MS: i64 = 60 * 60 * 1000;

/// `card` as the one question about `project`, for everyone who needs its answer.
pub(super) fn about(project: &Project, card: ActionRequest) -> ActionRequest {
    card.target(project.key.clone())
        .params(json!({ "project": project.key }))
        .shared()
        .pending_ttl(WAITS_MS)
        .resume(RESUME, json!({ "name": project.name }))
}

/// The minutes until the project may be asked about again, after a no.
pub(super) fn refused_for(paths: &GxserverPaths, key: &str) -> Option<i64> {
    let until = store::setting(paths, &format!("{REFUSED_UNTIL}{key}"))
        .ok()
        .flatten()?
        .parse::<i64>()
        .ok()?;
    let wait = until - now_ms();
    // One further off than an hour was noted before the clock was set back.
    (1..=AFTER_A_NO_MS)
        .contains(&wait)
        .then_some((wait + 59_999) / 60_000)
}

/// What an agent reads when its project has no yes.
pub(super) fn no_yes(paths: &GxserverPaths, key: &str) -> String {
    match refused_for(paths, key) {
        Some(minutes) => format!(
            "The user said no to running this project's commands there. Run the command on this computer. They can be asked again in {minutes} min."
        ),
        None => "The user wasn't asked about this project yet. Run the command again: Ghostex asks them once.".to_string(),
    }
}

/// The owner said yes to `request`: allows its project and spends it.
pub(super) fn approved(
    paths: &GxserverPaths,
    security: &SecurityState,
    request: &ApprovalRequest,
) -> Answer<()> {
    let kept = security.approvals.resume_of(&request.id, RESUME);
    let key = request
        .target
        .as_deref()
        .ok_or("This request no longer says which project it is about.")?;
    let name = kept.as_ref().and_then(|kept| kept["name"].as_str());
    let saved = store::allow_project(paths, key, name.unwrap_or("this project"));
    // Last, as the command that waits goes on when it is spent.
    security.approvals.spend_approved(&request.id);
    saved
}

/// The owner said no: nobody asks about this project again for an hour.
pub(super) fn denied(paths: &GxserverPaths, request: &ApprovalRequest) {
    let Some(key) = request.target.as_deref() else {
        return;
    };
    let until = (now_ms() + AFTER_A_NO_MS).to_string();
    if let Err(error) = store::save_setting(paths, &format!("{REFUSED_UNTIL}{key}"), &until) {
        eprintln!("[cloud boxes] the no to a project's first box wasn't saved: {error}");
    }
}

/// Whether the owner allowed the project another way meanwhile: in a terminal, or by starting a box
/// for it themselves.
pub(super) fn is_moot(paths: &GxserverPaths, request: &ApprovalRequest) -> bool {
    let key = request.target.as_deref();
    key.is_some_and(|key| matches!(store::project(paths, key), Ok(Some(_))))
}
