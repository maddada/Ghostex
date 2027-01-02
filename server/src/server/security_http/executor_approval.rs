//! The normal approval button may be a plain tap. Executor setup always needs a signature
//! from the authenticated desktop's scoped owner key or the phone's paired biometric key.
use crate::{
    security::{self, ApprovalRequest, Principal},
    server::AppState,
};
use ghostex_gx_protocol::approval::{executor_setup_payload, ApproverPresence};

pub(super) fn verify(
    state: &AppState,
    caller: &Principal,
    request: &ApprovalRequest,
    signature: &str,
) -> Result<(), (&'static str, String)> {
    let refused = || {
        (
            "forbidden",
            "Approve this Executor change in an updated Ghostex app on an owner computer or a paired phone, with your device lock."
                .to_string(),
        )
    };
    if signature.is_empty() || signature.len() > 1024 {
        return Err(refused());
    }
    let payload =
        executor_setup_payload(&state.metadata.server_id, request).map_err(|_| refused())?;
    let valid = |key: &ghostex_gx_protocol::approval::ApproverKey| {
        !matches!(
            key.presence,
            ApproverPresence::NoPrompt | ApproverPresence::Other(_)
        ) && security::verify_approval_signature(key, &payload, signature).is_ok()
    };
    let verified = match caller {
        Principal::Owner { device_id } => state
            .security
            .listed_owner_keys()
            .iter()
            .any(|key| &key.device_id == device_id && valid(key)),
        Principal::Device { device_id } => {
            use crate::remote_access::repository::{PairedDeviceStatus, RemotePairingRepository};
            let db = crate::storage::open_gxserver_database(&state.paths).map_err(|_| refused())?;
            RemotePairingRepository::new(&db)
                .find_device(device_id)
                .ok()
                .flatten()
                .filter(|device| {
                    device.status == PairedDeviceStatus::Paired && device.api_token_hash.is_some()
                })
                .and_then(|device| device.approver_key_id)
                .and_then(|id| state.security.approver_keys.get(&id))
                .is_some_and(|key| valid(&key))
        }
        _ => false,
    };
    verified.then_some(()).ok_or_else(refused)
}
