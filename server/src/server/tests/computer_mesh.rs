//! `/api/computerMesh`: who may call it, and one participant of the multi-process check
//! (server/tests/private_mesh.py).
use super::connected_computers_routes::{post, post_with_owner_header, register, temp_state};
use crate::connected_computers::{find, mesh, pairs, tests};
use axum::http::StatusCode;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ghostex_pair_route::mesh::{Access, Bundle, Member, Mesh, Record, Signed};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
};
use serde_json::{json, Value};

/// A key like the desktop app's, enrolled as this computer's own.
fn app_key(state: &crate::server::AppState, device: &str) -> EcdsaKeyPair {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
    let key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let approver = serde_json::from_value(json!({
        "keyId":"", "deviceId":device, "label":"Test app", "platform":"linux",
        "algorithm":"ecdsaP256Sha256", "publicKey":STANDARD.encode(key.public_key().as_ref()),
        "presence":"none", "addedAtMs":1,
    }))
    .unwrap();
    let kept = state.security.owner_keys.insert(approver).unwrap();
    state.security.note_app_owner_key(&kept.key_id);
    key
}

/// What the app does for one click: read the mesh, write the records for the click, sign them.
fn sign_click(key: &EcdsaKeyPair, status: &Value, click: &Value) -> Result<Value, String> {
    let on = click["on"] == true;
    let member = |ready: &Value| Member {
        end: serde_json::from_value(ready["end"].clone()).unwrap(),
        owner_key: ready["ownerKey"].as_str().map(str::to_owned),
    };
    let sign = |record: &Record| {
        let body = record.body().unwrap();
        let payload = Record::signing_payload(&body);
        Signed {
            signature: STANDARD.encode(key.sign(&SystemRandom::new(), &payload).unwrap()),
            body,
        }
    };
    let op = click["op"].as_str().unwrap();
    let mut full = None;
    let records = if op == "start" {
        let access = if on { Access::On } else { Access::Unset };
        vec![Mesh::start(member(&click["ready"]), access)]
    } else {
        let bundle = serde_json::from_value(status["mesh"]["records"].clone()).unwrap();
        let mesh = Mesh::open(&bundle).unwrap();
        let me = status["mesh"]["me"].as_str().unwrap();
        let now = crate::security::now_ms();
        let server = click["server"].as_str().unwrap_or_default();
        let who = mesh
            .members()
            .iter()
            .find(|m| m.member.end.server_id == server)
            .map_or("", |m| &m.id);
        let records = match op {
            "add" => mesh.add(me, member(&click["ready"]), on, now),
            "remove" => mesh.remove(me, who, now),
            "access" => mesh.switch(me, who, on, now).map(|r| vec![r]),
            "hub" => mesh.use_hub(me, who, now).map(|r| vec![r]),
            _ => panic!("unknown click {op}"),
        }
        .map_err(|e| e.to_string())?;
        full = Some(mesh);
        records
    };
    let signed = Bundle {
        records: records.iter().map(sign).collect(),
    };
    // What a joining computer gets: everything, with the new records in it.
    let full = match full {
        Some(mut mesh) => {
            mesh.merge(&signed);
            mesh.bundle()
        }
        None => signed.clone(),
    };
    Ok(json!({"bundle":signed,"full":full}))
}

#[tokio::test]
async fn only_the_owner_session_with_the_computers_token_reaches_the_mesh() {
    let _serial = tests::serial();
    tests::reset();
    let (_dir, state) = temp_state("Smesh1");
    let door = state
        .security
        .session_tokens
        .mint_door("dev-mesh", u64::MAX, 0);
    let session =
        state
            .security
            .session_tokens
            .mint_session("P1", "G1", crate::security::SessionRole::Agent);
    let ask = json!({"version":1,"action":"status"});
    for (token, owner) in [
        (state.auth_token.as_str(), None),
        (door.as_str(), None),
        (door.as_str(), Some(door.as_str())),
        (session.as_str(), None),
        (session.as_str(), Some(door.as_str())),
    ] {
        for action in ["status", "prepare", "apply", "join", "forget"] {
            let (status, body) = post_with_owner_header(
                &state,
                mesh::ENDPOINT,
                token,
                owner,
                json!({"version":1,"action":action,"expected":"Smesh1"}),
            )
            .await;
            assert!(
                matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
                "{action}: {status} {body}"
            );
        }
    }
    let (status, body) =
        post_with_owner_header(&state, mesh::ENDPOINT, &state.auth_token, Some(&door), ask).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["mesh"], Value::Null);
}

#[tokio::test]
async fn a_damaged_mesh_file_blocks_every_link_until_the_owner_puts_it_aside() {
    let _serial = tests::serial();
    tests::reset();
    let (_dir, state) = temp_state("Smesh2");
    let file = state.paths.root_dir.join("pairing/computer-mesh.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"{\"joined\":{}}").unwrap();
    mesh::restore(&state.paths, "Smesh2");
    register(
        &state,
        json!({"serverId":"S5leg","name":"Older link","baseUrl":"http://127.0.0.1:58877",
            "token":"legacy-tok","agentAccess":true}),
    )
    .await;
    assert!(!find("S5leg").unwrap().agent_access);
    let owner = state.security.session_tokens.mint_owner("dev-mesh");
    let (_, body) = post(
        &state,
        mesh::ENDPOINT,
        &owner,
        json!({"version":1,"action":"status"}),
    )
    .await;
    assert_eq!(body["result"]["broken"], true, "{body}");
    let (status, body) = post(
        &state,
        mesh::ENDPOINT,
        &owner,
        json!({"version":1,"action":"forget","expected":"Smesh2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(find("S5leg").unwrap().agent_access);
}

// Run in a separate process per participant, each with its own temporary profile and key.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "private test servers on a Tailnet, started by server/tests/private_mesh.py"]
async fn private_mesh_participant() {
    use std::io::{BufRead, Write};
    let server = std::env::var("GX_MESH_TEST_ID").unwrap();
    let (_dir, state) = temp_state(&server);
    crate::server::peer_http::start_peer_listener(state.clone()).await;
    // A project whose git address holds a token, which must not cross a link.
    let project = state.paths.root_dir.join("project").display().to_string();
    std::fs::create_dir_all(&project).unwrap();
    let made = json!({"name":"Project","path":project});
    let (status, body) = post(&state, "/api/createProject", &state.auth_token, made).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    crate::project_git_remote::set_cached_project_git_remote_for_test(
        &project,
        Some(crate::project_git_remote::ProjectGitRemote {
            origin_url: Some("https://user:FAKETOKEN@github.com/o/r".into()),
            repository_root_path: Some(project.clone()),
        }),
    );
    let device = format!("app-{server}");
    let key = app_key(&state, &device);
    let door = state
        .security
        .session_tokens
        .mint_door(&device, u64::MAX, 0);
    println!("PRIVATE READY");
    std::io::stdout().flush().unwrap();
    let mut lines = std::io::stdin().lock().lines();
    while let Some(Ok(line)) = lines.next() {
        let ask: Value = serde_json::from_str(&line).unwrap();
        let answer = match ask["do"].as_str().unwrap() {
            "mesh" => {
                let mut params = ask["params"].clone();
                params["version"] = json!(1);
                params["expected"] = json!(server);
                let (status, body) = post_with_owner_header(
                    &state,
                    mesh::ENDPOINT,
                    &state.auth_token,
                    Some(&door),
                    params,
                )
                .await;
                json!({"status":status.as_u16(),"result":body["result"],"message":body["message"]})
            }
            "sign" => match sign_click(&key, &ask["status"], &ask["click"]) {
                Ok(signed) => signed,
                Err(refused) => json!({"refused":refused}),
            },
            "read" => {
                let mesh = Mesh::open(&serde_json::from_value(ask["records"].clone()).unwrap());
                let mesh = mesh.unwrap();
                let read = |m: &ghostex_pair_route::mesh::Listed| {
                    json!({"id":m.id,"serverId":m.member.end.server_id,"access":m.access,
                        "hub":m.id == mesh.hub()})
                };
                json!({"members":mesh.members().iter().map(read).collect::<Vec<_>>()})
            }
            // An older link of the desktop app: does it still let agents through?
            "olderLink" => {
                let id = ask["target"].as_str().unwrap();
                register(
                    &state,
                    json!({"serverId":id,"machineId":"older","name":"Older",
                        "baseUrl":"http://127.0.0.1:1","token":"test-only","agentAccess":true}),
                )
                .await;
                let open = find(id).is_some_and(|c| c.agent_access);
                crate::connected_computers::unregister(id);
                json!({"open":open})
            }
            // What Settings writes for the computers saved on this one.
            "save" => {
                let file = crate::shared_settings_file::shared_settings_path(&state.paths);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                let settings = json!({"remoteMachines":ask["rows"]});
                std::fs::write(file, settings.to_string()).unwrap();
                json!({})
            }
            "removeSaved" => {
                pairs::forget_computer(&state.paths, ask["target"].as_str().unwrap());
                json!({})
            }
            "blockDirect" => {
                pairs::block_test_direct(ask["on"] == true);
                json!({})
            }
            "call" => {
                let id = ask["target"].as_str().unwrap();
                let (status, body) = post(
                    &state,
                    &format!("/api/computers/{id}/relay/api/listSessions"),
                    &state.auth_token,
                    json!({"includeStopped":false,"slim":true}),
                )
                .await;
                if status == StatusCode::OK {
                    // What `ghostex sessions --computer` reads next, and what stays off.
                    for (path, wanted) in [
                        ("/api/readPresentationSnapshot", StatusCode::OK),
                        ("/api/readSessionTerminalTail", StatusCode::FORBIDDEN),
                    ] {
                        let relay = format!("/api/computers/{id}/relay{path}");
                        let (status, body) =
                            post(&state, &relay, &state.auth_token, json!({"slim":true})).await;
                        assert_eq!(status, wanted, "{path}: {body}");
                        if wanted == StatusCode::OK {
                            let list = body.to_string();
                            assert!(list.contains("https://github.com/o/r"), "{list}");
                            assert!(!list.contains("FAKETOKEN"), "{list}");
                        }
                    }
                }
                json!({"status":status.as_u16(),"ok":body["ok"],"message":body["message"]})
            }
            // Any call to another computer, made by the user here or by an agent.
            "relay" => {
                let token = match ask["agent"] == true {
                    true => state.security.session_tokens.mint_session(
                        "P1",
                        "G1",
                        crate::security::SessionRole::Agent,
                    ),
                    false => state.auth_token.clone(),
                };
                let path = format!(
                    "/api/computers/{}/relay{}",
                    ask["target"].as_str().unwrap(),
                    ask["path"].as_str().unwrap()
                );
                let (status, body) = post(&state, &path, &token, ask["params"].clone()).await;
                json!({"status":status.as_u16(),"body":body})
            }
            other => panic!("unknown step {other}"),
        };
        println!("PRIVATE {answer}");
        std::io::stdout().flush().unwrap();
    }
}
