//! A page's copy online, its page on claude.ai and Send to Claude take the user's own click only: the desktop app's owner
//! session, which is a door session, gets in; the token file agents can read doesn't.

use super::connected_computers_routes::{post, temp_state};
use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn only_the_apps_door_session_puts_a_page_online_or_sends_it_to_claude() {
    let (_dir, state) = temp_state("Sclick");
    let door = state
        .security
        .session_tokens
        .mint_door("dev-app", u64::MAX, 0);
    let agent =
        state
            .security
            .session_tokens
            .mint_session("P1", "G1", crate::security::SessionRole::Agent);
    // No such page: a caller that gets in is told so, before anything is shared or started.
    let page = "0".repeat(32);
    let online = json!({ "op": "createPage", "pageId": page, "online": true });
    let calls = [
        (crate::sharing::SHARING_ENDPOINT, online),
        (
            crate::visual_pages::SEND_PAGE_TO_CLAUDE_ENDPOINT,
            json!({ "pageId": page }),
        ),
        (
            crate::sharing::SHARING_ENDPOINT,
            json!({ "op": "claudeRead", "pageId": page }),
        ),
    ];
    let refused = |status| matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
    for (path, params) in &calls {
        // No phone and no owner key yet: the token file still counts as the user.
        let (status, body) = post(&state, path, &state.auth_token, params.clone()).await;
        assert!(!refused(status), "{path} before a phone: {status} {body}");
    }
    state.security.note_owner_device(crate::security::now_ms());
    for (path, params) in &calls {
        let (status, body) = post(&state, path, &door, params.clone()).await;
        assert!(!refused(status), "{path} from the app: {status} {body}");
        for token in [state.auth_token.as_str(), agent.as_str()] {
            let (status, body) = post(&state, path, token, params.clone()).await;
            assert!(refused(status), "{path} from an agent: {status} {body}");
        }
    }
}
