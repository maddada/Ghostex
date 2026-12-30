//! Which computer a call goes to, and how its ids come back.

use super::*;
use crate::outside_apps::store::Projects;

fn app() -> OutsideApp {
    let app = json!({
        "id": "app-1", "name": "Claude", "returnHost": "claude.ai", "clientId": "client",
        "level": Level::Look, "enabled": true, "connectedAtMs": 1, "projects": Projects::All,
        "computers": [{ "serverId": "S2", "name": "Mini", "projects": Projects::Only(vec!["P1".into()]) }],
    });
    serde_json::from_value(app).unwrap()
}

#[test]
fn an_id_leads_to_its_computer_and_only_to_one_the_user_picked() {
    let app = app();
    let to = |arguments: Value| {
        let got = target("S1", &app, &arguments);
        got.map(|(there, own)| (there.map(|there| there.server_id), own))
    };
    let mini = Some("S2".to_string());
    let here = json!({ "chat": "P1:G4", "count": 3 });
    assert_eq!(to(here.clone()), Ok((None, here)));
    assert_eq!(
        to(json!({ "chat": "S2:P1:G4" })),
        Ok((mini.clone(), json!({ "chat": "P1:G4" })))
    );
    assert_eq!(
        to(json!({ "project": "S2:P1", "computer": "S2" })),
        Ok((mini.clone(), json!({ "project": "P1" })))
    );
    assert_eq!(
        to(json!({ "message": "S2:6f1c" })),
        Ok((mini, json!({ "message": "6f1c" })))
    );
    // This computer by its own id is this computer.
    assert_eq!(
        to(json!({ "chat": "S1:P1:G4" })),
        Ok((None, json!({ "chat": "P1:G4" })))
    );
    assert_eq!(to(json!({ "computer": "S3" })), Err(NO_COMPUTER.into()));
    assert_eq!(to(json!({ "chat": "S3:P1:G4" })), Err(NO_COMPUTER.into()));
    assert!(to(json!({ "chat": "S2:P1:G4", "computer": "S1" })).is_err());
}

#[test]
fn ids_come_back_with_their_computer_in_front() {
    let mut said = json!({
        "projects": [{ "id": "P1", "name": "Shop" }],
        "chats": [{ "chat": "P1:G4", "project": "Shop", "title": "P1:G4" }],
        "message": "6f1c",
        "messages": [{ "from": "user", "text": "chat P1:G4" }],
    });
    mark(&mut said, "S2");
    let marked = json!({
        "projects": [{ "id": "S2:P1", "name": "Shop" }],
        "chats": [{ "chat": "S2:P1:G4", "project": "Shop", "title": "P1:G4" }],
        "message": "S2:6f1c",
        "messages": [{ "from": "user", "text": "chat P1:G4" }],
    });
    assert_eq!(said, marked);
}
