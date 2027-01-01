//! The chats that wait for one answer: joining a request that waits, and leaving it.

use ghostex_gx_protocol::approval::{ApprovalRequest, ApprovalRequester, ApprovalStatus};

use super::{ApprovalStore, StoredRequest};

/// Adds the chat `asker` to `stored`, when it isn't there yet. Only a request gxserver carries out
/// itself has askers that wait together: any other approval is spent by one of them.
pub(super) fn join(stored: &mut StoredRequest, asker: ApprovalRequester, now_ms: u64) -> bool {
    if !stored.request.action.is_made_on_approval() {
        return false;
    }
    let Some((project_id, session_id)) = asker.chat() else {
        return false;
    };
    if stored.request.is_asked_by(project_id, session_id) {
        return false;
    }
    stored.request.also_asked_by.push(ApprovalRequester {
        asked_at_ms: Some(now_ms),
        ..asker
    });
    true
}

fn end(stored: &mut StoredRequest, why: &str, now_ms: u64) {
    stored.request.status = ApprovalStatus::Expired;
    stored.request.decided_at_ms = Some(now_ms);
    stored.ended = Some(why.to_string());
    stored.resume = None;
}

/// What [`ApprovalStore::drop_asker`] did.
#[derive(Default)]
pub struct Dropped {
    /// Still waiting for others.
    pub left: Vec<ApprovalRequest>,
    /// Nobody waits any more: now `expired`.
    pub ended: Vec<ApprovalRequest>,
}

impl ApprovalStore {
    /// The chat no longer waits for its joined requests (`why`, as in "the session that asked was
    /// closed"): each goes on for the others, and ends when it was the last. `id` narrows it to one.
    pub fn drop_asker(
        &self,
        id: Option<&str>,
        project_id: &str,
        session_id: &str,
        why: &str,
        now_ms: u64,
    ) -> Dropped {
        let mut requests = self.lock();
        let mut dropped = Dropped::default();
        for stored in requests.values_mut() {
            let request = &mut stored.request;
            if request.status != ApprovalStatus::Pending
                || !request.action.is_made_on_approval()
                || id.is_some_and(|id| id != request.id)
                || !request.is_asked_by(project_id, session_id)
            {
                continue;
            }
            let chat = Some((project_id, session_id));
            request.also_asked_by.retain(|asker| asker.chat() != chat);
            if request.requested_by.chat() != chat {
                dropped.left.push(request.clone());
            } else if !request.also_asked_by.is_empty() {
                request.requested_by = request.also_asked_by.remove(0);
                dropped.left.push(request.clone());
            } else {
                end(stored, why, now_ms);
                dropped.ended.push(stored.request.clone());
            }
        }
        if !dropped.left.is_empty() || !dropped.ended.is_empty() {
            self.save(&requests);
        }
        dropped
    }

    /// Ends `id`, which waits, for all who asked: nobody needs it any more (`why`, as in "the
    /// limit was raised already").
    pub fn withdraw(&self, id: &str, why: &str, now_ms: u64) -> Option<ApprovalRequest> {
        let mut requests = self.lock();
        let stored = requests
            .get_mut(id)
            .filter(|stored| stored.request.status == ApprovalStatus::Pending)?;
        stored.request.not_needed = true;
        end(stored, why, now_ms);
        let ended = stored.request.clone();
        self.save(&requests);
        Some(ended)
    }

    /// Ends `id` when it waits, or was approved and that approval isn't spent yet: what asked took
    /// its request back (`why`).
    pub fn withdraw_unspent(&self, id: &str, why: &str, now_ms: u64) -> Option<ApprovalRequest> {
        let mut requests = self.lock();
        let stored = requests.get_mut(id).filter(|stored| {
            matches!(
                stored.request.status,
                ApprovalStatus::Pending | ApprovalStatus::Approved
            )
        })?;
        stored.request.not_needed = true;
        end(stored, why, now_ms);
        let ended = stored.request.clone();
        self.save(&requests);
        Some(ended)
    }

    /// Whether this is the first alert about request `id`, which it then no longer is, after a
    /// restart too.
    pub fn note_announced(&self, id: &str) -> bool {
        let mut requests = self.lock();
        let Some(stored) = requests.get_mut(id).filter(|stored| !stored.announced) else {
            return false;
        };
        stored.announced = true;
        self.save(&requests);
        true
    }
}
