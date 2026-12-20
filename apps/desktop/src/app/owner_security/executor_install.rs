//! An explicit click, even when ordinary approval cards use one tap. Sign only with
//! this computer's key for the selected server, after the local system prompt.
use super::{
    ApprovalRequest, Transport, check_server_id, in_security_flow, owner_key_for,
    require_owner_session, rpc, text,
};
use ghostex_gx_protocol::approval::executor_setup_payload;
use serde_json::json;

pub(super) fn approve(transport: &Transport, request: &ApprovalRequest) -> Result<(), String> {
    in_security_flow(|| {
        if ghostex_owner_keys::uses_file_store() {
            return Err("Use a device with a system lock to approve this Executor change.".into());
        }
        require_owner_session(transport, false)?;
        let status =
            rpc(transport, "/api/securityStatus", json!({})).map_err(|(_, error)| error)?;
        let server = text(&status, "serverId").ok_or("Check the connected computer first.")?;
        check_server_id(transport, &server, false)?;
        let payload = executor_setup_payload(&server, request).map_err(|e| e.to_string())?;
        let key = owner_key_for(transport)?;
        ghostex_owner_keys::confirm_presence(&request.summary).map_err(|e| e.to_string())?;
        let signature = key.sign_b64(&payload).map_err(|e| e.to_string())?;
        rpc(
            transport,
            "/api/approveApprovalRequest",
            json!({"id": request.id, "signature": signature}),
        )
        .map(|_| ())
        .map_err(|(_, error)| error)
    })
}
