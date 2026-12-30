//! Who puts the question whether another computer's app may manage this one: that app's own call. Its
//! try over SSH gets in where that needs no question, and puts none.

use super::connected_computers_routes::{post, temp_state};
use serde_json::{json, Value};

#[tokio::test]
async fn a_try_over_ssh_puts_no_question_here() {
    let (_dir, state) = temp_state("Sasks");
    state.security.note_owner_device(crate::security::now_ms());
    let ask = |more: Value| {
        let mut params = json!({
            "scope": "door",
            "key": {
                "keyId": "", "deviceId": "desktop-1", "label": "Laptop (Ghostex app)",
                "platform": "linux", "algorithm": "ecdsaP256Sha256", "publicKey": "a2V5",
                "presence": "touchId", "addedAtMs": 0,
            },
        });
        params
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        params
    };
    let send = async |more: Value| {
        let path = crate::security::OWNER_KEY_ENROLL_ENDPOINT;
        let (_, body) = post(&state, path, &state.auth_token, ask(more)).await;
        body["error"].as_str().unwrap_or_default().to_owned()
    };
    let waiting = || {
        let now = crate::security::now_ms();
        let waiting = state.security.approvals.list_pending(now).into_iter();
        waiting.map(|request| request.id).collect::<Vec<_>>()
    };
    // Whatever that app says of asking, and from no real sign-in over SSH.
    let over_ssh = [
        json!({ "sshManagerEnroll": true }),
        json!({ "sshManagerEnroll": true, "askOwner": false }),
        json!({ "sshManagerEnroll": true, "askOwner": true }),
    ];
    for more in &over_ssh {
        assert_eq!(send(more.clone()).await, "ownerApprovalNeeded");
        assert!(waiting().is_empty(), "{more}");
    }
    // The click's own call does, once.
    send(json!({})).await;
    let asked = waiting();
    assert_eq!(asked.len(), 1);
    for more in &over_ssh {
        send(more.clone()).await;
        assert_eq!(waiting(), asked);
    }
    // After a no there, nothing the app does by itself brings it back.
    let deny = crate::security::APPROVALS_DENY_ENDPOINT;
    let owner = (state.security.session_tokens).mint_door("dev-app", u64::MAX, 0);
    let (status, body) = post(&state, deny, &owner, json!({ "id": asked[0] })).await;
    assert!(status.is_success(), "{status} {body}");
    for more in over_ssh.into_iter().chain([json!({ "askOwner": false })]) {
        assert_eq!(send(more).await, "ownerApprovalNeeded");
        assert!(waiting().is_empty());
    }
}
