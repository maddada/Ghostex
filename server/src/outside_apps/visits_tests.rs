//! Another computer passing on what an app asked there: what this one lets it do, and what it
//! never takes from the call.

use super::*;
use crate::outside_apps::events::tests::{rig, Rig};
use crate::outside_apps::store::Projects;

fn peer(id: &str) -> Principal {
    Principal::Peer {
        server_id: id.into(),
        name: "Laptop".into(),
        user_acted: None,
    }
}

async fn call(rig: &Rig, caller: &Principal, params: Value) -> (StatusCode, Value) {
    let path = OUTSIDE_APP_CALL_ENDPOINT.to_string();
    let body = json!({ "params": params });
    let answer =
        handle_outside_app_call_http(rig.state.clone(), caller, path, "r".into(), &body).await;
    let status = answer.response.status();
    let body = axum::body::to_bytes(answer.response.into_body(), usize::MAX);
    let body: Value = serde_json::from_slice(&body.await.unwrap()).unwrap();
    (status, body)
}

/// The app as computer S7 describes it: Shop only.
fn asks(rig: &Rig, level: &str, tool: &str, arguments: Value) -> Value {
    json!({
        "op": "tool", "tool": tool, "arguments": arguments,
        "app": { "id": "app-1", "name": "Claude", "kind": "claude", "level": level, "projects": [rig.shop.0] },
    })
}

async fn tool(rig: &Rig, level: &str, name: &str, arguments: Value) -> Result<Value, String> {
    let (status, body) = call(rig, &peer("S7"), asks(rig, level, name, arguments)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    match body["result"]["no"].as_str() {
        Some(no) => Err(no.to_string()),
        None => Ok(body["result"]["said"].clone()),
    }
}

#[tokio::test]
async fn only_another_computer_asks_this() {
    let rig = rig();
    let ask = asks(&rig, "look", "list_projects", json!({}));
    let agent = Principal::Session {
        project_id: rig.shop.0.clone(),
        session_id: rig.shop.1.clone(),
        role: crate::security::SessionRole::Agent,
    };
    for caller in [agent, Principal::LocalAgent] {
        let (status, _) = call(&rig, &caller, ask.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn an_app_from_there_reaches_what_it_was_given_and_no_more() {
    let rig = rig();
    let projects = tool(&rig, "look", "list_projects", json!({}))
        .await
        .unwrap();
    assert_eq!(
        projects["projects"],
        json!([{ "id": rig.shop.0, "name": "Shop" }])
    );
    let diary = json!({ "chat": format!("{}:{}", rig.diary.0, rig.diary.1) });
    assert!(tool(&rig, "look", "read_chat", diary).await.is_err());

    let shop = format!("{}:{}", rig.shop.0, rig.shop.1);
    let send = json!({ "chat": shop, "text": "Hi" });
    assert!(tool(&rig, "look", "send_message", send).await.is_err());
    let stop = tool(&rig, "start", "stop_chat", json!({ "chat": shop })).await;
    assert!(stop.is_err(), "agents of another computer can't either");
    assert!(tool(&rig, "all", "list_projects", json!({})).await.is_err());
    assert!(tool(&rig, "look", "delete_chat", json!({})).await.is_err());

    let strange = json!({ "op": "sudo" });
    let (status, _) = call(&rig, &peer("S7"), strange).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn it_is_shown_here_and_stopped_here() {
    let rig = rig();
    tool(&rig, "look", "list_projects", json!({}))
        .await
        .unwrap();
    let service = &rig.state.outside_apps;
    let shown = service.read()["visitors"].clone();
    assert_eq!(shown.as_array().unwrap().len(), 1);
    assert_eq!(
        (
            &shown[0]["computerId"],
            &shown[0]["computer"],
            &shown[0]["name"]
        ),
        (&json!("S7"), &json!("Laptop"), &json!("Claude"))
    );
    assert_eq!(stop(service, "S7", "app-1", true).await, Ok(Closed::Saved));
    let no = tool(&rig, "look", "list_projects", json!({})).await;
    assert!(no.unwrap_err().contains("stopped this app"));
    // The same app over another computer is another one, and so is this computer's own.
    let ask = asks(&rig, "look", "list_projects", json!({}));
    let (_, other) = call(&rig, &peer("S8"), ask).await;
    assert!(other["result"]["said"].is_object(), "{other}");
    assert!(rig.app().enabled);

    let _ = stop(service, "S7", "app-1", false).await.unwrap();
    assert!(tool(&rig, "look", "list_projects", json!({})).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_waited_needs_a_new_word_from_its_computer() {
    let rig = rig();
    tool(&rig, "look", "list_projects", json!({}))
        .await
        .unwrap();
    let ask = |id: &'static str, within: i64| {
        let state = rig.state.clone();
        tokio::task::spawn_blocking(move || ask_again(&state, id, within))
    };
    assert!(
        ask("app-1", 0).await.unwrap().is_ok(),
        "this computer's own"
    );
    assert!(ask("S7/app-1", 60_000).await.unwrap().is_ok());
    // S7 isn't connected here, so nobody can say that the user still lets it.
    let old = ask("S7/app-1", -1).await.unwrap();
    assert!(matches!(old, Err(NotNow::Unasked)));
    let unknown = ask("S9/app-1", 60_000).await.unwrap();
    assert!(matches!(unknown, Err(NotNow::Over(_))));
    let stopped = stop(&rig.state.outside_apps, "S7", "app-1", true).await;
    assert_eq!(stopped, Ok(Closed::Saved));
    let over = ask("S7/app-1", 60_000).await.unwrap();
    assert!(matches!(over, Err(NotNow::Over(_))));

    // Its own computer may still describe it a moment later: stopped here stays stopped.
    let runtime = rig.runtime();
    let known = read_app(
        "S7",
        "Laptop",
        &asks(&rig, "look", "list_projects", json!({}))["app"],
    )
    .unwrap();
    runtime.visits.keep(known);
    let still = || tools::still_in(runtime, "S7/app-1", Level::Look).is_ok();
    assert!(!still());
    let _ = stop(&rig.state.outside_apps, "S7", "app-1", false)
        .await
        .unwrap();
    assert!(still());
}

#[tokio::test]
async fn the_other_computer_hears_only_of_what_it_may_know() {
    let rig = rig();
    let still = |server_id: &'static str| elsewhere::still(&rig.state, server_id, "app-1");
    assert_eq!(still("S7"), json!({ "app": null }));
    let there = crate::outside_apps::store::There {
        server_id: "S7".into(),
        name: "Laptop".into(),
        projects: Projects::Only(vec!["P9".into()]),
    };
    let store = &rig.runtime().store;
    let given = store.change(|apps| apps.app_mut("app-1").unwrap().computers = vec![there]);
    assert_eq!(given, Ok(()));
    let said = still("S7");
    assert_eq!(said["app"]["projects"], json!(["P9"]));
    assert_eq!(said["app"]["level"], "look");
    assert_eq!(still("S8"), json!({ "app": null }));
}
