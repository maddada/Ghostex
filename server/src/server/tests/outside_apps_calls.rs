//! Over HTTP, connecting an app outside Ghostex takes the desktop app's owner session: a door
//! session gets in, the token file and an agent's own token never do, not even before this computer
//! has an owner device.

use super::connected_computers_routes::{post, temp_state};
use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn the_token_file_never_connects_an_app() {
    let (_dir, state) = temp_state("Sapps");
    let tokens = &state.security.session_tokens;
    let door = tokens.mint_door("dev-app", u64::MAX, 0);
    let agent = tokens.mint_session("P1", "G1", crate::security::SessionRole::Agent);
    let path = crate::outside_apps::OUTSIDE_APPS_ENDPOINT;
    // Nothing is opened: a window that doesn't exist is as far as a caller that gets in comes.
    let look = json!({ "op": "look", "windowId": "none", "code": "ABCDEF" });
    for owner_device in [false, true] {
        if owner_device {
            state.security.note_owner_device(crate::security::now_ms());
        }
        for token in [state.auth_token.as_str(), agent.as_str()] {
            let (status, body) = post(&state, path, token, look.clone()).await;
            assert!(
                matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
                "{status} {body}"
            );
        }
        let (status, body) = post(&state, path, &door, look.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"], "windowClosed", "{body}");
    }
    let (status, body) = post(&state, path, &state.auth_token, json!({ "op": "read" })).await;
    assert_eq!(
        (status, &body["result"]["on"]),
        (StatusCode::OK, &json!(false))
    );
}
