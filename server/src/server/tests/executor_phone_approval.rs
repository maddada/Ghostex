//! A paired phone can sign and approve an agent's Executor setup request (`InstallExecutor` /
//! `UseLocalExecutor`) with its biometric approver key over `executor_setup_payload`, while
//! unsigned taps, wrong-domain signatures, tampered card text, wrong-server signatures, NoPrompt
//! keys, legacy/revoked/unkeyed phones, token-file callers and the requesting agent itself are all
//! refused.

use base64::Engine as _;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

use super::*;
use crate::remote_access::{PairedDeviceStatus, RemotePairedDeviceRecord, RemotePairingRepository};
use crate::security::{ActionRequest, ApprovalRequest, Principal, SensitiveAction};
use ghostex_gx_protocol::approval::{
    approval_signing_payload, executor_setup_payload, ApprovalRequester, ApprovalStatus,
    ApproverKey, ApproverKeyAlgorithm, ApproverPresence,
};

fn temp_state() -> (tempfile::TempDir, Arc<AppState>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    (temp, test_app_state(paths))
}

fn new_p256_key() -> (EcdsaKeyPair, String) {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
    let key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let pub_b64 = base64::engine::general_purpose::STANDARD.encode(key.public_key().as_ref());
    (key, pub_b64)
}

fn sign_b64(key: &EcdsaKeyPair, payload: &[u8]) -> String {
    let rng = SystemRandom::new();
    let sig = key.sign(&rng, payload).unwrap();
    base64::engine::general_purpose::STANDARD.encode(sig.as_ref())
}

fn enroll_paired_phone(
    state: &AppState,
    id: &str,
    presence: ApproverPresence,
    status: PairedDeviceStatus,
    attach_approver_key: bool,
) -> (String, EcdsaKeyPair) {
    let (key, public_key) = new_p256_key();
    let approver_key_id = if attach_approver_key {
        let enrolled = state
            .security
            .add_approver_key(
                ApproverKey {
                    key_id: String::new(),
                    device_id: id.to_string(),
                    label: "Test phone".to_string(),
                    platform: "android".to_string(),
                    algorithm: ApproverKeyAlgorithm::EcdsaP256Sha256,
                    public_key,
                    presence,
                    added_at_ms: 0,
                },
                crate::security::now_ms(),
            )
            .expect("add approver key");
        Some(enrolled.key_id)
    } else {
        None
    };

    let token = crate::auth::mint_device_api_token();
    let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
    RemotePairingRepository::new(&db)
        .insert_device(&RemotePairedDeviceRecord {
            id: id.to_string(),
            name: "Test phone".to_string(),
            platform: "android".to_string(),
            ssh_key_fingerprint: format!("SHA256:{id}"),
            api_token_hash: Some(crate::auth::hash_device_api_token(&token)),
            paired_at: "2026-12-28T10:00:00.000Z".to_string(),
            status,
            approver_key_id,
            ..Default::default()
        })
        .expect("insert phone");
    crate::remote_access::reload_device_api_tokens(&db, &state.device_api_tokens)
        .expect("reload device tokens");
    (token, key)
}

fn create_executor_request(
    state: &AppState,
    action: SensitiveAction,
) -> (Principal, ActionRequest, ApprovalRequest) {
    let server = state.metadata.server_id.clone();
    let caller = Principal::Session {
        project_id: "proj-1".to_string(),
        session_id: "sess-1".to_string(),
        role: crate::security::SessionRole::Agent,
    };
    let requester = ApprovalRequester {
        kind: "session".to_string(),
        label: "Agent chat".to_string(),
        project_id: Some("proj-1".to_string()),
        session_id: Some("sess-1".to_string()),
        device_id: None,
        asked_at_ms: None,
    };
    let req = match action {
        SensitiveAction::InstallExecutor => ActionRequest::new(
            SensitiveAction::InstallExecutor,
            format!("Install Executor on TestBox ({server})?"),
        )
        .target(server.clone())
        .params(json!({"installer": "https://executor.sh/docs/install.sh", "serverId": server}))
        .detail("Run https://executor.sh/docs/install.sh once as your user for all workspaces."),
        SensitiveAction::UseLocalExecutor => ActionRequest::new(
            SensitiveAction::UseLocalExecutor,
            format!("Use local Executor on TestBox ({server})?"),
        )
        .target(server.clone())
        .params(json!({"origin": "http://127.0.0.1:4312", "serverId": server}))
        .detail("All workspaces will use local apps at 127.0.0.1:4312."),
        _ => unreachable!(),
    };
    let pending = state
        .security
        .approvals
        .create(&caller, requester, &req, crate::security::now_ms())
        .request;
    (caller, req, pending)
}

async fn approve(
    state: &Arc<AppState>,
    token: &str,
    id: &str,
    signature: &str,
) -> (StatusCode, Value) {
    let routed = route_http(
        state.clone(),
        rpc_request(
            crate::security::APPROVALS_APPROVE_ENDPOINT,
            token,
            json!({ "params": { "id": id, "signature": signature } }),
        ),
        "exec-phone-test".to_string(),
    )
    .await;
    let status = routed.response.status();
    (status, response_json(routed.response).await)
}

#[tokio::test]
async fn paired_phone_with_biometric_key_approves_install_and_local_executor() {
    let (_temp, state) = temp_state();
    let (phone_token, phone_key) = enroll_paired_phone(
        &state,
        "phone-bio",
        ApproverPresence::Biometric,
        PairedDeviceStatus::Paired,
        true,
    );

    for action in [
        SensitiveAction::InstallExecutor,
        SensitiveAction::UseLocalExecutor,
    ] {
        let (session, action_req, pending) = create_executor_request(&state, action);
        let payload =
            executor_setup_payload(&state.metadata.server_id, &pending).expect("setup payload");
        let signature = sign_b64(&phone_key, &payload);

        let (status, body) = approve(&state, &phone_token, &pending.id, &signature).await;
        assert_eq!(status, StatusCode::OK, "body={body}");
        assert_eq!(body["ok"], true, "body={body}");
        assert_eq!(body["result"]["request"]["status"], "approved");

        let spent = state
            .security
            .approvals
            .consume(
                &pending.id,
                &session,
                &action_req,
                crate::security::now_ms(),
            )
            .expect("requesting session spends approved request");
        assert_eq!(spent.id, pending.id);
        assert!(
            state
                .security
                .approvals
                .consume(
                    &pending.id,
                    &session,
                    &action_req,
                    crate::security::now_ms()
                )
                .is_err(),
            "single-use approval cannot be spent twice"
        );
    }
}

#[tokio::test]
async fn executor_setup_refuses_unsigned_wrong_domain_tampered_noprompt_unpaired_legacy_revoked_session_and_local_agent(
) {
    let (_temp, state) = temp_state();
    let (phone_token, phone_key) = enroll_paired_phone(
        &state,
        "phone-bio",
        ApproverPresence::Biometric,
        PairedDeviceStatus::Paired,
        true,
    );
    let (noprompt_token, noprompt_key) = enroll_paired_phone(
        &state,
        "phone-noprompt",
        ApproverPresence::NoPrompt,
        PairedDeviceStatus::Paired,
        true,
    );
    let (nokey_token, nokey_key) = enroll_paired_phone(
        &state,
        "phone-nokey",
        ApproverPresence::Biometric,
        PairedDeviceStatus::Paired,
        false,
    );
    let (legacy_token, legacy_key) = enroll_paired_phone(
        &state,
        "phone-legacy",
        ApproverPresence::Biometric,
        PairedDeviceStatus::Paired,
        true,
    );
    {
        let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
        db.execute(
            "UPDATE remote_paired_devices SET status = 'legacy' WHERE id = 'phone-legacy'",
            [],
        )
        .expect("mark phone legacy");
    }
    let (revoked_token, revoked_key) = enroll_paired_phone(
        &state,
        "phone-revoked",
        ApproverPresence::Biometric,
        PairedDeviceStatus::Paired,
        true,
    );
    {
        let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
        RemotePairingRepository::new(&db)
            .remove_device("phone-revoked")
            .expect("remove revoked phone");
    }
    let session_token = state
        .security
        .issue_session_token(
            "proj-1",
            "sess-1",
            crate::security::SessionRole::Agent,
            false,
        )
        .expect("issue session token");

    let (_session, _action_req, pending) =
        create_executor_request(&state, SensitiveAction::UseLocalExecutor);
    let server = &state.metadata.server_id;
    let valid_payload = executor_setup_payload(server, &pending).unwrap();

    // 1. Plain unsigned tap from a paired phone.
    let (status, body) = approve(&state, &phone_token, &pending.id, "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 2. Signature over ordinary approval_signing_payload (pre-update phone).
    let ordinary = approval_signing_payload(server, &pending).unwrap();
    let (status, body) = approve(
        &state,
        &phone_token,
        &pending.id,
        &sign_b64(&phone_key, &ordinary),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 3. Cross-action domain replay (install prefix signed for a useLocalExecutor card).
    let wrong_domain = String::from_utf8(valid_payload.clone()).unwrap().replacen(
        "ghostex-executor-local-v1\n",
        "ghostex-executor-install-v1\n",
        1,
    );
    let (status, body) = approve(
        &state,
        &phone_token,
        &pending.id,
        &sign_b64(&phone_key, wrong_domain.as_bytes()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 4. Cross-server replay (signed for a different serverId).
    let mut other_server = pending.clone();
    other_server.target = Some("S-other".to_string());
    let wrong_server_payload = executor_setup_payload("S-other", &other_server).unwrap();
    let (status, body) = approve(
        &state,
        &phone_token,
        &pending.id,
        &sign_b64(&phone_key, &wrong_server_payload),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 5. Tampered card text signed by the phone.
    let mut tampered = pending.clone();
    tampered.detail = Some("Different text.".to_string());
    let tampered_payload = executor_setup_payload(server, &tampered).unwrap();
    let (status, body) = approve(
        &state,
        &phone_token,
        &pending.id,
        &sign_b64(&phone_key, &tampered_payload),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 6. Paired phone whose approver key has NoPrompt presence.
    let (status, body) = approve(
        &state,
        &noprompt_token,
        &pending.id,
        &sign_b64(&noprompt_key, &valid_payload),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 7. Paired phone without an enrolled approver_key_id.
    let (status, body) = approve(
        &state,
        &nokey_token,
        &pending.id,
        &sign_b64(&nokey_key, &valid_payload),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 8. Legacy (not Paired) phone row (refused at auth or executor verify).
    let (status, body) = approve(
        &state,
        &legacy_token,
        &pending.id,
        &sign_b64(&legacy_key, &valid_payload),
    )
    .await;
    assert!(
        matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
        "status={status} body={body}"
    );
    assert_eq!(body["ok"], false);

    // 9. Revoked/removed phone row (even before device token cache reloads).
    let (status, body) = approve(
        &state,
        &revoked_token,
        &pending.id,
        &sign_b64(&revoked_key, &valid_payload),
    )
    .await;
    assert!(
        matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
        "status={status} body={body}"
    );
    assert_eq!(body["ok"], false);

    // 10. Requesting agent session token itself.
    let (status, body) = approve(
        &state,
        &session_token,
        &pending.id,
        &sign_b64(&phone_key, &valid_payload),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // 11. Token-file / SSH-only caller (LocalAgent), even carrying a valid signature.
    let (status, body) = approve(
        &state,
        &state.auth_token,
        &pending.id,
        &sign_b64(&phone_key, &valid_payload),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "forbidden");

    // Request is still pending after every refused attempt.
    let still = state
        .security
        .approvals
        .read(
            &pending.id,
            &Principal::Device {
                device_id: "phone-bio".to_string(),
            },
            crate::security::now_ms(),
        )
        .expect("still pending");
    assert_eq!(still.status, ApprovalStatus::Pending);
}

#[tokio::test]
async fn mesh_phone_backfill_enables_older_paired_row_and_refuses_mismatches() {
    use crate::remote_access::{mesh_phones, StoredDeviceKey};
    use ghostex_pair_route::phones::{row_id, ApprovesWith, Card};

    let (_temp, state) = temp_state();
    let (device_keypair, device_pub_b64) = new_p256_key();
    let (approver_keypair, approver_pub_b64) = new_p256_key();
    let (other_keypair, other_pub_b64) = new_p256_key();
    let _ = (device_keypair, other_keypair);

    let mesh_id = row_id(&state.metadata.server_id, "phone-mesh-old");
    let token = crate::auth::mint_device_api_token();
    let tools = mesh_phones::Tools {
        paths: state.paths.clone(),
        tailcat: state.tailcat_runtime.clone(),
        tokens: state.device_api_tokens.clone(),
        security: state.security.clone(),
    };
    let card = Card {
        name: "Older mesh phone".to_string(),
        platform: "android".to_string(),
        device_key: device_pub_b64.clone(),
        ssh_key:
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAII6H2ItzXhMok/wLl3qiXgbUEJTCLsoMO+I3XoVqHPV/ test"
                .to_string(),
        easy_key: None,
        approver_key: Some(ApprovesWith {
            algorithm: "ecdsaP256Sha256".to_string(),
            public_key: approver_pub_b64.clone(),
        }),
        n: 0,
    };

    let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
    let repo = RemotePairingRepository::new(&db);

    // Pre-#3038 mesh-paired row: status=Paired, matching device_key, approver_key_id=None.
    let older_row = RemotePairedDeviceRecord {
        id: mesh_id.clone(),
        name: "Older mesh phone".to_string(),
        platform: "android".to_string(),
        ssh_key_fingerprint: "SHA256:mesh-old".to_string(),
        api_token_hash: Some(crate::auth::hash_device_api_token(&token)),
        paired_at: "2026-12-26T10:00:00.000Z".to_string(),
        status: PairedDeviceStatus::Paired,
        device_key: Some(StoredDeviceKey {
            algorithm: "ecdsaP256Sha256".to_string(),
            public_key: device_pub_b64.clone(),
            key_id: "dk-old".to_string(),
        }),
        approver_key_id: None,
        ..Default::default()
    };
    repo.insert_device(&older_row)
        .expect("insert older mesh row");
    crate::remote_access::reload_device_api_tokens(&db, &state.device_api_tokens)
        .expect("reload tokens");

    // 1. Mismatched device_key is refused and leaves approver_key_id None.
    let mut foreign_card = card.clone();
    foreign_card.device_key = other_pub_b64.clone();
    assert!(!mesh_phones::backfill_approver_key(&tools, &db, &older_row, &foreign_card).unwrap());
    assert!(repo
        .find_device(&mesh_id)
        .unwrap()
        .unwrap()
        .approver_key_id
        .is_none());

    // 2. Non-mesh row id is refused.
    let mut non_mesh_row = older_row.clone();
    non_mesh_row.id = "direct-phone-1".to_string();
    assert!(!mesh_phones::backfill_approver_key(&tools, &db, &non_mesh_row, &card).unwrap());

    // 3. Legacy row is refused.
    let mut legacy_row = older_row.clone();
    legacy_row.status = PairedDeviceStatus::Legacy;
    assert!(!mesh_phones::backfill_approver_key(&tools, &db, &legacy_row, &card).unwrap());

    // 4. Matching signed mesh card backfills approver_key_id and enables Executor approval.
    assert!(mesh_phones::backfill_approver_key(&tools, &db, &older_row, &card).unwrap());
    let updated = repo.find_device(&mesh_id).unwrap().unwrap();
    let backfilled_key_id = updated
        .approver_key_id
        .clone()
        .expect("approver_key_id backfilled");

    // 5. A second backfill never overwrites an existing approver_key_id.
    let mut different_approver_card = card.clone();
    different_approver_card.approver_key = Some(ApprovesWith {
        algorithm: "ecdsaP256Sha256".to_string(),
        public_key: other_pub_b64,
    });
    assert!(
        !mesh_phones::backfill_approver_key(&tools, &db, &updated, &different_approver_card)
            .unwrap()
    );
    assert_eq!(
        repo.find_device(&mesh_id)
            .unwrap()
            .unwrap()
            .approver_key_id
            .as_deref(),
        Some(backfilled_key_id.as_str())
    );
    drop(db);

    // 6. The backfilled older mesh-paired phone can now sign and approve UseLocalExecutor.
    let (session, action_req, pending) =
        create_executor_request(&state, SensitiveAction::UseLocalExecutor);
    let payload = executor_setup_payload(&state.metadata.server_id, &pending).unwrap();
    let (status, body) = approve(
        &state,
        &token,
        &pending.id,
        &sign_b64(&approver_keypair, &payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={body}");
    assert_eq!(body["result"]["request"]["status"], "approved");
    state
        .security
        .approvals
        .consume(
            &pending.id,
            &session,
            &action_req,
            crate::security::now_ms(),
        )
        .expect("consume approved request");
}
