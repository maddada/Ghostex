//! Brings a sound a chat names to this page's player: gxserver hands out a link to the one file
//! (server/src/file_links/), which its audio element reads when Play is pressed.
//! SEE-ALSO: the app's own, apps/desktop/src/app/session_chat/sounds.rs.

use std::time::Duration;

use gpui::{App, Task};
use serde_json::json;

use crate::app::sound_player::{SoundData, SoundFailure};

/// How often, half a second apart, Play looks again for a sound its computer is still saving.
const TRIES_WHILE_COMING: usize = 180;

pub(crate) fn session_chat_sound(
    project_id: String,
    session_id: String,
    path: String,
    coming: bool,
    cx: &mut App,
) -> Task<Result<SoundData, SoundFailure>> {
    cx.spawn(async move |cx| {
        let mut tries = if coming { TRIES_WHILE_COMING } else { 1 };
        loop {
            tries -= 1;
            match read(&project_id, &session_id, &path).await {
                Err(SoundFailure::Gone) if tries > 0 => {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                }
                found => return found,
            }
        }
    })
}

async fn read(project_id: &str, session_id: &str, path: &str) -> Result<SoundData, SoundFailure> {
    let base = crate::app::gx_store::web_transport::current_endpoint()
        .map(|endpoint| endpoint.base_url)
        .ok_or(SoundFailure::Unreachable)?;
    let ask = |action: &str, field: &str| {
        let params = json!({
            "action": action, "projectId": project_id, "sessionId": session_id, field: path,
        });
        crate::app::gx_store::gx_rpc(None, "/api/runProjectDocsAction", params)
    };
    // The link to one file, or for a path written from the chat's folder the browser link.
    let mut answer = ask("openSessionFileLink", "filePath").await;
    if !answer.as_ref().is_ok_and(|it| it["linkPath"].is_string()) {
        answer = ask("browserLink", "path").await;
    }
    let answer = answer.map_err(|_| SoundFailure::Unreachable)?;
    let link = answer["linkPath"]
        .as_str()
        .filter(|link| link.starts_with('/'))
        .ok_or(SoundFailure::Gone)?;
    // The page's code may not read a file link, its audio element may (server/src/file_links/serve.rs).
    Ok(SoundData::Address(format!("{base}{link}?raw=1")))
}
