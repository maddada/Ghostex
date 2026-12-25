//! What GBots (server/src/gbots/computer/) read and start on Cloud Boxes: the user's boxes, this
//! month's spend, and a GBot chat's start on its box through the same create-with-reuse path a
//! new chat's Cloud Box pick takes.

use std::sync::Arc;

use ghostex_gx_protocol::cloud_box::{
    CloudBox, CloudBoxDraftRef, CloudBoxState, CloudSpend, CreateParams,
};

use super::{create, registry, runs, spend};
use crate::domain::DomainStateError;
use crate::security::{Principal, SessionRole};
use crate::server::AppState;

/// The boxes a GBot may be given: every box not deleted or being deleted.
pub(crate) fn boxes(state: &AppState) -> Result<Vec<CloudBox>, DomainStateError> {
    Ok(registry::rows(&state.paths)?
        .into_iter()
        .filter(|row| !matches!(row.state, CloudBoxState::Deleted | CloudBoxState::Deleting))
        .collect())
}

/// This month's Cloud Box spend, as Settings > Cloud Boxes shows it.
pub(crate) fn month_spend(state: &AppState) -> CloudSpend {
    spend::read_spend(state)
}

/// Starts `draft`'s session on `box_id` (waking the box when it is stopped), in its own worktree
/// of the box's project; returns at once with the box row. When an agent or a routine opened the chat
/// and the box may not start by itself, the user gets a card from that chat (`runs/chat_boxes.rs`).
pub(crate) async fn start_draft_on_box(
    state: Arc<AppState>,
    box_project_id: &str,
    draft: CloudBoxDraftRef,
    box_id: &str,
    starter: runs::Starter,
) -> Result<CloudBox, DomainStateError> {
    let chat = Principal::Session {
        project_id: draft.project_id.clone(),
        session_id: draft.session_id.clone(),
        role: SessionRole::Agent,
    };
    runs::check_inside(&state, starter, box_id, &chat)?;
    let request = CreateParams {
        project_id: box_project_id.to_string(),
        provider: None,
        snapshot_id: None,
        size: None,
        blank: None,
        draft: Some(draft),
        reuse_box_id: Some(box_id.to_string()),
        idempotency_key: None,
    };
    Ok(create::create(state, request, starter).await?.cloud_box)
}
