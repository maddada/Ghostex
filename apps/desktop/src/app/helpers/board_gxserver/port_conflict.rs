//! Another copy of Ghostex has this copy's gxserver port (CDXC:ServerDaemon 2026-12-17 WHY in
//! packages/paths/src/port_conflict.rs): the app names it instead of "Couldn't reach Ghostex".

use std::sync::Mutex;
use std::time::{Duration, Instant};

use ghostex_paths::port_conflict::{OTHER_COPY_CODE, other_copy};

use crate::app::helpers::{
    GPUI_GXSERVER_PRODUCT, GPUI_GXSERVER_PROTOCOL_VERSION, gpui_local_gxserver_api_port,
};

/// How long one look at the port answers every call that was refused: each call the app makes is
/// while the other copy has the port, a launch's dozens at once.
const LOOK_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// The sentence naming the other copy of Ghostex on this copy's gxserver port, when one answers
/// there. Reads the port's process, so never on the main thread without a refusal to explain.
pub(crate) fn gpui_other_ghostex_copy_message() -> Option<String> {
    static LAST_LOOK: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    let mut last = LAST_LOOK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((at, message)) = last.as_ref()
        && at.elapsed() < LOOK_AGAIN_AFTER
    {
        return message.clone();
    }
    let message = other_copy(gpui_local_gxserver_api_port()).map(|copy| copy.to_string());
    *last = Some((Instant::now(), message.clone()));
    message
}

/// A call's answer, with the refusal of this copy's token by another copy of Ghostex reworded to
/// name that copy. Any other answer is unchanged.
pub(super) fn explain_other_ghostex_copy(
    answer: Result<(u16, String), String>,
) -> Result<(u16, String), String> {
    if !matches!(answer, Ok((401, _))) {
        return answer;
    }
    let Some(message) = gpui_other_ghostex_copy_message() else {
        return answer;
    };
    Ok((
        401,
        serde_json::json!({
            "ok": false,
            "error": OTHER_COPY_CODE,
            "message": message,
            "product": GPUI_GXSERVER_PRODUCT,
            "protocolVersion": GPUI_GXSERVER_PROTOCOL_VERSION,
        })
        .to_string(),
    ))
}
