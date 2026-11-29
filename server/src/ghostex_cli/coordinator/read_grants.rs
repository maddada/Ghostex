//! The CLI's half of handing a thread the file its brief came from
//! (server/src/coordinators/read_grants.rs).

use serde_json::json;

use crate::ghostex_cli::{args::Flags, rpc::call_gxserver_rpc};

/// Tells gxserver that the message for `(project_id, session_id)` was read from `body_file`, so
/// that thread's Native chat reads the file and its folder without a card. gxserver hands them
/// only when the caller is that thread's own coordinator; from anyone else, for standard input,
/// or on a gxserver too old to know the call, nothing happens and the message goes out as before.
pub(crate) fn hand_body_file(
    body_file: Option<&str>,
    project_id: &str,
    session_id: &str,
    flags: &Flags,
) {
    let Some(path) = body_file.filter(|path| crate::ghostex_cli::args::named_body_file(Some(path)))
    else {
        return;
    };
    let Ok(path) = std::path::absolute(path) else {
        return;
    };
    if project_id.is_empty() || session_id.is_empty() {
        return;
    }
    let _ = call_gxserver_rpc(
        crate::coordinators::SESSION_READ_GRANTS_ENDPOINT,
        &json!({
            "op": "hand",
            "projectId": project_id,
            "sessionId": session_id,
            "path": path.to_string_lossy(),
        }),
        flags,
    );
}
