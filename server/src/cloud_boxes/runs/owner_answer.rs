//! The owner's answer to what agents ask them about the boxes: more money (`raise.rs`), or a
//! project's first box (`project_ask.rs`). SEE-ALSO: server/src/owner_asks/, which shows both.

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};

use super::store::Answer;
use super::{project_ask, raise};
use crate::paths::GxserverPaths;
use crate::security::SecurityState;
use crate::server::AppState;

fn is_about_a_project(request: &ApprovalRequest) -> bool {
    request.action == SensitiveAction::UseCloudBoxes
}

/// Does what the owner said yes to, and spends it.
pub(crate) fn ask_approved(
    paths: &GxserverPaths,
    security: &SecurityState,
    request: &ApprovalRequest,
) -> Answer<()> {
    if is_about_a_project(request) {
        project_ask::approved(paths, security, request)
    } else {
        raise::approved(paths, security, request)
    }
}

pub(crate) fn ask_denied(paths: &GxserverPaths, request: &ApprovalRequest) {
    if is_about_a_project(request) {
        project_ask::denied(paths, request);
    } else {
        raise::denied(paths);
    }
}

/// Why nobody needs the answer any more, when the owner allowed it in another way meanwhile.
pub(crate) fn ask_is_moot(state: &AppState, request: &ApprovalRequest) -> Option<&'static str> {
    if is_about_a_project(request) {
        project_ask::is_moot(&state.paths, request).then_some("the project was allowed already")
    } else {
        raise::is_moot(state, request).then_some("the limit was raised already")
    }
}

/// What an agent whose command ended before the answer is told of it.
#[derive(Clone, Copy)]
pub(crate) enum Told {
    Yes,
    No,
    /// Allowed another way meanwhile.
    NotNeeded,
}

/// SEE-ALSO: packages/gx-chat-core/src/transcript/internal_wake.rs, which knows how these begin.
pub(crate) fn ask_words(paths: &GxserverPaths, request: &ApprovalRequest, told: Told) -> String {
    let asked = &request.summary;
    let (now, another_way) = if is_about_a_project(request) {
        let now = match told {
            Told::No => "Run the work on this computer.",
            _ => "It holds for the whole project. Run your command again if you still need it.",
        };
        (now.to_string(), "allowed this project")
    } else {
        (raise::limit_today(paths), "raised the cloud box limit")
    };
    match told {
        Told::Yes => format!("Ghostex: the user said yes to \"{asked}\". {now}"),
        Told::No => format!(
            "Ghostex: the user said no to \"{asked}\". {now} It can be asked again in an hour."
        ),
        Told::NotNeeded => {
            format!("Ghostex: the user {another_way}, so \"{asked}\" no longer waits. {now}")
        }
    }
}
