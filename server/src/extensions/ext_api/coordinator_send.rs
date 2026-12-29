//! A panel click is checked against the saved action, not an extension callback.
//! The ordinary chat send path owns delivery, deduplication, waking and queueing.

use ghostex_gx_protocol::extension_panel::{
    MessageCoordinatorAction, PanelAction, PanelBlockBody, PanelMenuItem, PanelRow,
};
use serde_json::{json, Value};

use super::{
    forbidden, require_enabled, require_permission, AppState, ExtensionError, ExtensionPermission,
    PanelSurface,
};
use crate::extensions::{ExtensionResult, PanelRecord};

/// Match only real action slots. An extension's arbitrary callback data can itself
/// contain something shaped like an action.
fn offered(body: &PanelBlockBody, item: Option<&str>, message: &MessageCoordinatorAction) -> bool {
    let matches =
        |action: &PanelAction| matches!(action, PanelAction::MessageCoordinator(m) if m == message);
    let slot = |id: Option<&str>, action: Option<&PanelAction>, menu: Option<&[PanelMenuItem]>| {
        id == item
            && (action.is_some_and(matches)
                || menu
                    .unwrap_or_default()
                    .iter()
                    .any(|entry| matches(&entry.action)))
    };
    let row = |r: &PanelRow| slot(r.id.as_deref(), r.action.as_ref(), r.menu.as_deref());
    match body {
        PanelBlockBody::Rows { items } => items.iter().any(row),
        PanelBlockBody::Map { groups, .. } => groups.iter().flat_map(|g| &g.items).any(row),
        PanelBlockBody::Checklist { items, .. } => items
            .iter()
            .any(|i| slot(Some(&i.id), i.action.as_ref(), i.menu.as_deref())),
        PanelBlockBody::Buttons { items } => items
            .iter()
            .any(|b| slot(b.id.as_deref(), Some(&b.action), None)),
        PanelBlockBody::Empty { action, .. } => slot(None, action.as_ref(), None),
        _ => false,
    }
}

fn tapped_message(
    record: &PanelRecord,
    params: &Value,
) -> ExtensionResult<MessageCoordinatorAction> {
    let message: MessageCoordinatorAction =
        serde_json::from_value(params["messageCoordinator"].clone())
            .map_err(|_| ExtensionError::bad_request("Invalid coordinator message."))?;
    if message.submit != Some(true)
        || message.draft.trim().is_empty()
        || message.project.trim().is_empty()
    {
        return Err(ExtensionError::bad_request(
            "Choose a Send action on the panel.",
        ));
    }
    if params["baseRevision"].as_u64() != Some(record.revision)
        || !record.document.blocks.iter().any(|block| {
            Some(block.id.as_str()) == params["blockId"].as_str()
                && offered(&block.body, params["itemId"].as_str(), &message)
        })
    {
        return Err(ExtensionError {
            code: "conflict",
            message: "The panel changed. Check the message and try again.".into(),
        });
    }
    Ok(message)
}

/// A checked tap: the message, and the other computer its coordinator is on, if it is on one.
#[derive(Debug)]
pub(super) struct Tap {
    pub(super) elsewhere: Option<String>,
    pub(super) body: Value,
}

pub(super) fn prepare(state: &AppState, params: &Value) -> ExtensionResult<Tap> {
    let registry = &state.extension_registry;
    let id = params["extension"].as_str().unwrap_or_default();
    let extension = registry.sidebar_extension(id)?;
    require_enabled(&extension)?;
    let permission = ExtensionPermission::CoordinatorsMessage;
    require_permission(&extension, permission)?;
    if !extension.manifest.permissions.contains(&permission) {
        return Err(forbidden("This extension cannot send to coordinators."));
    }
    let surface = PanelSurface::parse(params["surface"].as_str(), params["session"].as_str())?;
    let record = registry
        .panels()
        .read(&extension.manifest, &extension.payload_dir, &surface)?;
    let message = tapped_message(&record, params)?;
    let own = |project: Option<&str>| -> ExtensionResult<(String, Option<String>)> {
        let db = crate::storage::open_gxserver_database(&state.paths)
            .map_err(|_| ExtensionError::internal("Could not open the project list."))?;
        let repository = crate::domain::DomainRepository::new(&db, &state.metadata.server_id);
        let project = match project {
            Some(project) => project.to_string(),
            None => repository
                .with_projects(|projects| {
                    ghostex_gx_core::extension_panel::resolve_panel_project(
                        &message.project,
                        projects
                            .iter()
                            .filter_map(|p| Some((p["projectId"].as_str()?, p["path"].as_str()))),
                        crate::resume_lookup::home_dir().to_str(),
                    )
                })
                .map_err(|_| ExtensionError::internal("Could not read the project list."))?
                .ok_or_else(|| ExtensionError::not_found("This project is no longer available."))?,
        };
        let main = crate::coordinators::main_coordinator_of(&db, &repository, &project);
        Ok((project, main.map(|(_, session)| session)))
    };
    let (project, _) = own(None)?;
    // The project's one main coordinator, which can be on another computer; no database
    // connection is held while the computers are asked.
    let here = &state.metadata.server_id;
    let found = crate::coordinators::joined_main::joined_mains(state, Some(&project))
        .ok()
        .and_then(|mut found| found.pop())
        .map(|found| found.write_to);
    // An approved link carries no message as the user's own (sender_mark.rs), so a tap goes only
    // to a computer that is connected itself, else to this one's own coordinator.
    let takes_users_message = |main: &crate::coordinators::joined_main::MainCoordinator| {
        main.server_id == *here || crate::connected_computers::find(&main.server_id).is_some()
    };
    let is_only_linked = found
        .as_ref()
        .is_some_and(|main| !takes_users_message(main));
    let joined = found.filter(takes_users_message);
    let (elsewhere, project, session) = match joined {
        Some(main) => (
            (main.server_id != *here).then_some(main.server_id),
            main.project_id,
            main.session_id,
        ),
        None => {
            let (project, session) = own(Some(&project))?;
            let session = session.ok_or_else(|| {
                ExtensionError::not_found(if is_only_linked {
                    "This project's coordinator is on a computer a review can't be sent to from here. Send it from that computer."
                } else {
                    "Start a coordinator in this project first."
                })
            })?;
            (None, project, session)
        }
    };
    let body = send_body(&project, &session, &message.draft, &params["sendRequestId"])?;
    Ok(Tap { elsewhere, body })
}

fn send_body(project: &str, session: &str, text: &str, request: &Value) -> ExtensionResult<Value> {
    let id = request
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 80)
        .ok_or_else(|| ExtensionError::bad_request("A panel send needs a request id."))?;
    // Never forward a caller's draftVersion, attachments, target override or delivery options.
    Ok(json!({"params": {
        "projectId": project, "sessionId": session, "text": text,
        "sendRequestId": format!("panel-{id}"), "preserveDraft": true,
    }}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::validate_panel_document;

    #[tokio::test]
    async fn installed_grant_and_main_coordinator_are_checked_on_each_tap() {
        use crate::extensions::{
            store_entry_for_install, write_store, ExtensionInstallApproval, ExtensionManifest,
        };
        use std::fs;

        let temp = tempfile::tempdir().unwrap();
        let state = crate::server::tests::helpers::test_app_state(
            crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf())),
        );
        let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
        let repo = crate::domain::DomainRepository::new(&db, &state.metadata.server_id);
        let project = repo
            .create_project(
                json!({"name":"Reviews","path":temp.path()})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        let project_id = project["projectId"].as_str().unwrap();
        let mut params = tap();
        params["extension"] = json!("reviews");
        params["surface"] = json!("sidebar");
        params["baseRevision"] = json!(0);
        params["sendRequestId"] = json!("click");
        params["messageCoordinator"]["project"] = json!(temp.path());
        params["sessionId"] = json!("ignore");
        params["text"] = json!("ignore");
        params["draftVersion"] = json!("ignore");
        let payload = state.extension_registry.installed_dir().join("reviews");
        fs::create_dir_all(&payload).unwrap();
        let manifest = json!({
            "name":"reviews", "title":"Reviews", "version":"1.0.0", "description":"Review a change",
            "author":"Example", "icon":"icon.svg", "categories":["Productivity"], "kind":"sidebar",
            "sidebar":{"mode":{"title":"Reviews"},"panel":"panel.json"},
            "permissions":["sessions.open","coordinators.message"]
        });
        fs::write(payload.join("ghostex-extension.json"), manifest.to_string()).unwrap();
        fs::write(payload.join("icon.svg"), "<svg/>").unwrap();
        fs::write(
            payload.join("panel.json"),
            document(json!({"messageCoordinator":params["messageCoordinator"]})).to_string(),
        )
        .unwrap();
        let manifest: ExtensionManifest = serde_json::from_value(manifest).unwrap();
        let install = |permissions| {
            let approval = ExtensionInstallApproval {
                version: manifest.version.clone(),
                permissions,
                ..Default::default()
            };
            let entry = store_entry_for_install(&manifest, None, Some(&approval));
            write_store(
                &state.paths.extensions_store_file,
                &[("reviews".to_string(), entry)].into(),
            )
            .unwrap();
        };
        install(vec![ExtensionPermission::CoordinatorsMessage]);
        assert_eq!(prepare(&state, &params).unwrap_err().code, "notFound");
        let add = || {
            let session = repo.create_session(json!({
                "projectId":project_id,"kind":"agent","agentId":"codex","title":"Coordinator",
                "lifecycleState":"running","providerState":{"lifecycleState":"exists"}
            }).as_object().unwrap(),false).unwrap();
            let id = session["sessionId"].as_str().unwrap();
            crate::coordinators::insert_coordinator(&db, project_id, id, "", "").unwrap();
            (project_id.to_string(), id.to_string())
        };
        let first = add();
        let second = add();
        for key in [second, first] {
            crate::coordinators::set_main_coordinator(&db, &repo, &key, None).unwrap();
            assert_eq!(
                prepare(&state, &params).unwrap().body,
                send_body(
                    project_id,
                    &key.1,
                    "Review #12\nKeep it small.",
                    &json!("click")
                )
                .unwrap()
            );
        }
        // A sleeping coordinator receives a startup queue row. Preserve even an identical
        // draft from a phone that predates versioned sends.
        let mut send = prepare(&state, &params).unwrap().body["params"].clone();
        let queue = |route: &str, value: &Value| {
            crate::session_chat_queue::handle_session_chat_queue_endpoint(
                &state.paths,
                &state.metadata.server_id,
                route,
                value.as_object().unwrap(),
            )
            .unwrap();
        };
        queue(
            "/api/setSessionChatDraft",
            &json!({"projectId":project_id,"sessionId":send["sessionId"],"clientId":"phone","content":send["text"]}),
        );
        send["startupSend"] = json!(true);
        queue("/api/queueSessionChatPrompt", &send);
        let draft = crate::session_chat_queue::read_session_chat_draft_content(
            &db,
            project_id,
            send["sessionId"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(draft.as_deref(), send["text"].as_str());
        install(vec![ExtensionPermission::SessionsOpen]);
        assert_eq!(prepare(&state, &params).unwrap_err().code, "forbidden");
    }

    fn tap() -> Value {
        json!({"blockId":"reviews","itemId":"row","baseRevision":7,
               "messageCoordinator":{"project":"~/work","draft":"Review #12\nKeep it small.","submit":true}})
    }

    fn document(action: Value) -> Value {
        json!({"schema":1,"blocks":[{"id":"reviews","type":"rows","items":[
            {"id":"row","title":"Review","menu":[{"title":"Send","action":action}]}
        ]}]})
    }

    fn record(action: Value) -> PanelRecord {
        PanelRecord {
            revision: 7,
            updated_at: None,
            document: validate_panel_document(&document(action), |_| true).unwrap(),
        }
    }

    #[test]
    fn only_an_explicit_current_click_can_send() {
        let tap = tap();
        let saved = record(json!({"messageCoordinator":tap["messageCoordinator"]}));
        assert_eq!(
            tapped_message(&saved, &tap).unwrap().draft,
            "Review #12\nKeep it small."
        );
        for (field, value) in [
            ("itemId", json!("other")),
            ("blockId", json!("other")),
            ("baseRevision", json!(6)),
        ] {
            let mut changed = tap.clone();
            changed[field] = value;
            assert!(tapped_message(&saved, &changed).is_err());
        }
        for (field, value) in [
            ("draft", json!("other")),
            ("project", json!("elsewhere")),
            ("submit", json!(false)),
        ] {
            let mut changed = tap.clone();
            changed["messageCoordinator"][field] = value;
            assert!(tapped_message(&saved, &changed).is_err());
        }
        let callback = record(
            json!({"extension":{"name":"review","data":{"messageCoordinator":tap["messageCoordinator"]}}}),
        );
        assert!(tapped_message(&callback, &tap).is_err());
    }

    #[test]
    fn draft_permission_does_not_become_a_send_grant() {
        let message = &tap()["messageCoordinator"];
        let action = json!({"messageCoordinator":message});
        let send_only = |p| p == ExtensionPermission::CoordinatorsMessage;
        let open_only = |p| p == ExtensionPermission::SessionsOpen;
        assert!(validate_panel_document(&document(action.clone()), send_only).is_ok());
        assert!(validate_panel_document(&document(action.clone()), open_only).is_ok());
        assert!(validate_panel_document(&document(action.clone()), |_| false).is_err());
        let parsed: PanelAction = serde_json::from_value(action).unwrap();
        assert_eq!(parsed.required_permission(), Some("coordinators.message"));
        for submit in [None, Some(false)] {
            let mut draft = json!({"messageCoordinator":{"project":"id","draft":"review"}});
            if let Some(value) = submit {
                draft["messageCoordinator"]["submit"] = json!(value);
            }
            assert!(validate_panel_document(&document(draft.clone()), open_only).is_ok());
            assert!(validate_panel_document(&document(draft), send_only).is_err());
        }
    }

    #[test]
    fn send_has_only_the_selected_text_target_and_retry_id() {
        assert!(send_body("a", "main", "Review", &Value::Null).is_err());
        let body = send_body("a", "main", "Review", &json!("same")).unwrap();
        assert_eq!(
            body,
            json!({"params":{"projectId":"a","sessionId":"main","text":"Review","sendRequestId":"panel-same","preserveDraft":true}})
        );
    }
}
