//! Two computers connected from a paired phone (apps/mobile/app/src/machines/linkComputers.ts): the
//! request it answers itself says so, and a computer is never paired with itself.

use base64::Engine as _;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

use super::*;
use crate::remote_access::{RemotePairedDeviceRecord, RemotePairingRepository};
use ghostex_gx_protocol::approval::{ApprovalRequest, ApprovalStatus};
use ghostex_gx_protocol::pairing::DEVICE_KEY_ALGORITHM;

fn temp_state() -> (tempfile::TempDir, Arc<AppState>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    (temp, test_app_state(paths))
}

fn paired_phone(state: &AppState) -> String {
    let token = crate::auth::mint_device_api_token();
    let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
    RemotePairingRepository::new(&db)
        .insert_device(&RemotePairedDeviceRecord {
            id: "phone1".to_string(),
            name: "Test phone".to_string(),
            platform: "android".to_string(),
            ssh_key_fingerprint: "SHA256:phone1".to_string(),
            api_token_hash: Some(crate::auth::hash_device_api_token(&token)),
            paired_at: "2026-12-25T10:00:00.000Z".to_string(),
            ..Default::default()
        })
        .expect("insert phone");
    crate::remote_access::reload_device_api_tokens(&db, &state.device_api_tokens)
        .expect("reload device tokens");
    token
}

async fn post(
    state: &Arc<AppState>,
    path: &str,
    token: &str,
    params: Value,
) -> (StatusCode, Value) {
    let routed = route_http(
        state.clone(),
        rpc_request(path, token, json!({ "params": params })),
        "link".to_string(),
    )
    .await;
    let status = routed.response.status();
    (status, response_json(routed.response).await)
}

fn code(state: &AppState) -> crate::remote_access::pairing_code::RemotePairingSecret {
    let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
    state
        .remote_pairing_runtime
        .ensure_secret(&db)
        .expect("code")
}

/// Another computer asks to pair with `secret`; the request it left waiting.
fn ask_to_pair(state: &AppState, secret: &str) -> ApprovalRequest {
    crate::remote_access::pair_device::forget_pair_device_attempts();
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
    let key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let params = crate::remote_access::pair_device::parse_pair_device_params(&json!({
        "secret": secret,
        "deviceName": "Laptop",
        "platform": "macos",
        "kind": "computer",
        "tailcatClientKey": format!("nodekey:{}", "2".repeat(64)),
        "deviceKey": {
            "algorithm": DEVICE_KEY_ALGORITHM,
            "publicKey": base64::engine::general_purpose::STANDARD.encode(key.public_key().as_ref()),
        },
    }))
    .expect("params");
    let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
    let started = crate::remote_access::pair_device::begin_pairing(
        &db,
        &state.remote_pairing_runtime,
        &state.security,
        params,
        &state.paths,
        "S01",
    )
    .expect("begin");
    let now = crate::security::now_ms();
    let pending = state
        .remote_pairing_runtime
        .pending(&started.pending_id, now)
        .expect("pending");
    state
        .security
        .approvals
        .read(
            &pending.approval_id,
            &crate::security::Principal::LocalAgent,
            now,
        )
        .expect("request")
}

#[tokio::test]
async fn a_request_the_phone_answers_says_until_when_and_still_waits_for_its_approval() {
    let (_temp, state) = temp_state();
    let secret = code(&state);
    let now = crate::security::now_ms();
    state
        .remote_pairing_runtime
        .note_phone_linking(&secret.secret_hash, now);

    let request = ask_to_pair(&state, &secret.secret);
    let until = request.phone_answers_until_ms.expect("the phone answers");
    assert!(until > now && until <= crate::security::now_ms() + 30_000);
    // Only the card waits: nobody has approved anything, and it still lapses as before.
    assert_eq!(request.status, ApprovalStatus::Pending);
    assert!(request.expires_at_ms > until);

    // The next code is nobody's: its request shows its card at once.
    let request = ask_to_pair(&state, &code(&state).secret);
    assert_eq!(request.phone_answers_until_ms, None);
}

#[tokio::test]
async fn a_computer_given_its_own_code_refuses_to_pair_with_itself() {
    let (_temp, state) = temp_state();
    let phone = paired_phone(&state);
    let secret = code(&state).secret;
    let params = json!({
        "address": "tcExample", "port": 58744, "secret": secret, "name": "Me", "user": "me", "sshPort": 22,
    });
    let (status, body) = post(&state, "/api/connectBackToComputer", &phone, params).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "sameComputer");
    // Nothing was asked, and the code is still good for the computer it was meant for.
    assert!(state.remote_pairing_runtime.is_live_secret(&secret));
}

#[tokio::test]
async fn a_paired_phone_reads_which_computers_are_saved_here() {
    let (_temp, state) = temp_state();
    let phone = paired_phone(&state);
    let settings = crate::shared_settings_file::shared_settings_path(&state.paths);
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let mut machines = vec![
        json!({ "id": "remote-1", "name": "Laptop", "computerServerId": "S90" }),
        json!({ "id": "remote-2", "name": "Off", "disabled": true }),
    ];
    let save = |machines: &[serde_json::Value]| {
        std::fs::write(&settings, json!({ "remoteMachines": machines }).to_string()).unwrap();
    };
    save(&machines);
    let (status, body) = post(&state, "/api/listConnectedComputers", &phone, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["savedServerIds"], json!(["S90"]));

    // One whose id isn't known yet could be any computer, so nothing is claimed.
    machines.push(json!({ "id": "remote-3", "name": "Never connected" }));
    save(&machines);
    let (_, body) = post(&state, "/api/listConnectedComputers", &phone, json!({})).await;
    assert_eq!(body["result"]["savedServerIds"], serde_json::Value::Null);
}
