//! A phone's asks to change the mesh ([`SensitiveAction::MeshChange`]). Nothing here approves one
//! by itself: [`ApprovalStore::spend_mesh`] is called under the mesh's lock, with the change
//! already signed by the owner's app and checked (connected_computers/mesh/requests.rs).
use super::{lapsed, ApprovalError, ApprovalStore, StoredRequest};
use crate::security::Principal;
use ghostex_gx_protocol::approval::{ApprovalRequest, ApprovalStatus, PhoneCheck, SensitiveAction};

/// What `/api/approveApprovalRequest` answers for one: an older app, a phone, the terminal.
pub(super) const SIGNED_ONLY: &str =
    "Approve this in an updated Ghostex app on one of your computers.";

fn is_mesh(stored: &StoredRequest) -> bool {
    stored.request.action == SensitiveAction::MeshChange
}

impl ApprovalStore {
    /// The asks still waiting, each with who asked.
    pub(crate) fn waiting_for_mesh(&self, now_ms: u64) -> Vec<(ApprovalRequest, Principal)> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        requests
            .values()
            .filter(|stored| is_mesh(stored) && stored.request.status == ApprovalStatus::Pending)
            .map(|stored| (stored.request.clone(), stored.requester.clone()))
            .collect()
    }

    /// The newest ask of `requester`, with why it was withdrawn if it was.
    pub(crate) fn last_for_mesh(
        &self,
        requester: &Principal,
        now_ms: u64,
    ) -> Option<(ApprovalRequest, Option<String>)> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        requests
            .values()
            .filter(|stored| is_mesh(stored) && stored.requester == *requester)
            .max_by_key(|stored| stored.request.created_at_ms)
            .map(|stored| (stored.request.clone(), stored.ended.clone()))
    }

    /// Changes how far the PIN of the ask `id` is, while it waits: only for `requester` when one is
    /// given. Returns the ask as it is then.
    pub(crate) fn check_for_mesh(
        &self,
        id: &str,
        requester: Option<&Principal>,
        now_ms: u64,
        change: impl FnOnce(&mut PhoneCheck),
    ) -> Option<ApprovalRequest> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let stored = requests
            .get_mut(id)
            .filter(|stored| is_mesh(stored) && stored.request.status == ApprovalStatus::Pending)
            .filter(|stored| requester.is_none_or(|by| stored.requester == *by))?;
        let check = stored.request.mesh_change.as_mut()?.check.as_mut()?;
        let was = check.clone();
        change(check);
        let changed = *check != was;
        let request = stored.request.clone();
        if changed {
            self.save(&requests);
        }
        Some(request)
    }

    /// Ends the ask `id` if it still waits: only for `requester` when one is given.
    pub(crate) fn withdraw_for_mesh(
        &self,
        id: &str,
        requester: Option<&Principal>,
        why: &str,
        now_ms: u64,
    ) -> Option<ApprovalRequest> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let stored = requests
            .get_mut(id)
            .filter(|stored| is_mesh(stored) && stored.request.status == ApprovalStatus::Pending)
            .filter(|stored| requester.is_none_or(|by| stored.requester == *by))?;
        stored.request.status = ApprovalStatus::Expired;
        stored.request.decided_at_ms = Some(now_ms);
        stored.ended = Some(why.to_string());
        let ended = stored.request.clone();
        self.save(&requests);
        Some(ended)
    }

    /// Marks the ask `checked` approved by `by` and spent, in one step, so it counts once.
    pub(crate) fn spend_mesh(
        &self,
        checked: &ApprovalRequest,
        by: &Principal,
        now_ms: u64,
    ) -> Result<ApprovalRequest, ApprovalError> {
        let mut requests = self.lock();
        self.sweep_and_save(&mut requests, now_ms);
        let stored = requests
            .get_mut(&checked.id)
            .filter(|stored| is_mesh(stored))
            .ok_or(ApprovalError::NotFound)?;
        match &stored.request.status {
            ApprovalStatus::Pending => {}
            ApprovalStatus::Expired => return Err(lapsed(stored)),
            other => return Err(ApprovalError::NotPending(other.clone())),
        }
        let Principal::Owner { device_id } = by else {
            return Err(ApprovalError::BadPayload(SIGNED_ONLY.to_string()));
        };
        if stored.request != *checked || stored.requester == *by {
            return Err(ApprovalError::Mismatch);
        }
        stored.request.status = ApprovalStatus::Consumed;
        stored.request.decided_at_ms = Some(now_ms);
        stored.request.decided_by = Some(device_id.clone());
        stored.request.decided_by_kind = Some(by.kind().to_string());
        let spent = stored.request.clone();
        self.save(&requests);
        Ok(spent)
    }
}
