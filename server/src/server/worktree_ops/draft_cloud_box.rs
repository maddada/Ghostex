use super::*;

use ghostex_gx_protocol::cloud_box::{
    CloudBoxRemember, DraftCloudBox, CLOUD_BOX_RUNTIME_SETTINGS_KEY,
};

use super::draft_worktree::DraftMoveRequest;

/*
CDXC:CloudBoxes 2026-12-25 DECISION:
User: "when user picks option to run a chat on remote box we should run agent cli locally and start box for him remotely for agent to do all the work there except editing code (do soemthing like the boost basically", and "i dont want agents on remote machine for now it's a headache", "let's keep this fully for later". So the first message of a Cloud Box draft starts the chat on this computer in the draft's own folder, with the "Heavy work on a box" Boost on it, and the folder's box starts at the same time so it is ready for the first command. The user's own pick is their yes for the project, so no card asks again; anyone else's start leaves the card to the first `ghostex cloud run`. Supersedes the 2026-11-02 rule that the first message started the agent on the box (its boot card, snapshots and reused boxes); boxes made that way go on working.
Still from 2026-11-02 (Q1027 "third segment", Q1010 "per project", Q1013): Cloud Box is a third choice of the new chat's tray, remembered per project like the other two, and picking it starts and bills nothing until a message is sent.
SEE-ALSO: server/src/server/worktree_ops/draft_worktree.rs (the move this rides on),
server/src/cloud_boxes/runs/job.rs (`begin_early`), packages/gx-chat-core/src/extras/boosts.rs (the
Boost), packages/gx-chat-core/src/menus/cloud_box.rs (the segment and the picker).
*/

/// The tray mode of the Cloud Box segment.
pub(crate) const MODE_CLOUD_BOX: &str = "cloudBox";
/// The Boost a Cloud Box chat's first message carries (gx-chat-core's `extras/boosts.rs`).
const HEAVY_WORK_BOOST: &str = "cloud-box";

/// Whether the Cloud Boxes built-in extension is on, its default read from the catalog (off since
/// 2026-11-27, packages/settings-catalog/src/data/defaults.rs).
pub(crate) fn cloud_boxes_enabled(state: &AppState) -> bool {
    ghostex_settings_catalog::built_in_extensions::enabled_in_value(
        crate::shared_settings_file::read_shared_settings(&state.paths).as_ref(),
        ghostex_settings_catalog::built_in_extensions::CLOUD_BOXES,
    )
}

async fn cloud_call(
    state: &AppState,
    params: Value,
) -> std::result::Result<Value, DomainStateError> {
    let Value::Object(params) = params else {
        return Err(DomainStateError::bad_request(
            "Cloud Boxes params must be an object.",
        ));
    };
    // None of the calls here starts a box.
    let starter = crate::cloud_boxes::Starter::Agent;
    crate::cloud_boxes::endpoint::dispatch(Arc::new(state.clone()), &params, starter).await
}

/// The draft's own Cloud Box picks (`runtimeSettings.cloudBox`), when it has any.
fn draft_picks(session: &Value) -> Option<DraftCloudBox> {
    session
        .pointer(&format!(
            "/runtimeSettings/{CLOUD_BOX_RUNTIME_SETTINGS_KEY}"
        ))
        .cloned()
        .and_then(|stored| serde_json::from_value(stored).ok())
}

/// What the tray's Cloud Box segment and its picker need, read on every full tray read:
/// `{enabled, remembered, draft, providers, snapshots, boxes, sizes, prices, spend, agentbox}`. Each part
/// the registry cannot answer is left empty, so the segment still shows and explains.
pub(crate) async fn cloud_box_facts(state: &AppState, project: &Value, session: &Value) -> Value {
    if !cloud_boxes_enabled(state) {
        return json!({ "enabled": false });
    }
    let project_id = project
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let part = |value: std::result::Result<Value, DomainStateError>, key: &str| {
        value
            .ok()
            .and_then(|value| value.get(key).cloned())
            .unwrap_or(Value::Null)
    };
    let (providers, snapshots, boxes, sizes, spend, settings) = tokio::join!(
        cloud_call(state, json!({ "action": "providers" })),
        cloud_call(
            state,
            json!({ "action": "snapshots", "projectId": project_id })
        ),
        cloud_call(state, json!({ "action": "list", "projectId": project_id })),
        cloud_call(state, json!({ "action": "sizes" })),
        cloud_call(state, json!({ "action": "spend" })),
        cloud_call(
            state,
            json!({ "action": "projectSettings", "projectId": project_id })
        ),
    );
    let prices = sizes
        .as_ref()
        .map_or(Value::Null, |sizes| sizes["prices"].clone());
    let settings = part(settings, "settings");
    let remembered = settings.get("remember").and_then(Value::as_str) == Some("cloud");
    let providers = part(providers, "providers");
    let boxes = part(boxes, "boxes");
    let draft = draft_picks(session);
    if !offers_cloud_box(&providers, &boxes, remembered, draft.is_some()) {
        return json!({ "enabled": false });
    }
    json!({
        "enabled": true,
        // The agent stays on this computer; a client with an older gxserver draws the box's picker.
        "agentStaysHere": true,
        "remembered": remembered,
        "settings": settings,
        "draft": draft,
        "providers": providers,
        "snapshots": part(snapshots, "snapshots"),
        "boxes": boxes,
        "sizes": part(sizes, "sizes"),
        "prices": prices,
        "spend": spend.unwrap_or(Value::Null),
    })
}

/// Whether the bar offers its Cloud Box segment: Cloud Boxes is set up
/// (`cloud_boxes_set_up`: a cloud provider connected, or a box of the project), or the project's
/// last choice was Cloud Box, or this draft already has Cloud Box picks.
///
/// CDXC:CloudBoxes 2026-11-04 SEE-ALSO: packages/gx-protocol/src/cloud_box/provider.rs
/// (`cloud_boxes_set_up` and its DECISION), which the New Thread picker's chip follows too.
fn offers_cloud_box(providers: &Value, boxes: &Value, remembered: bool, has_draft: bool) -> bool {
    let providers: Vec<ghostex_gx_protocol::cloud_box::CloudProvider> =
        serde_json::from_value(providers.clone()).unwrap_or_default();
    let has_boxes = boxes.as_array().is_some_and(|boxes| !boxes.is_empty());
    remembered
        || has_draft
        || ghostex_gx_protocol::cloud_box::cloud_boxes_set_up(&providers, has_boxes)
}

/// Writes the project's remembered tray choice: the Cloud Box segment (`cloud`) or one of the
/// other two (`local`). Only a change is written.
pub(crate) async fn remember_project_choice(
    state: &AppState,
    project_id: &str,
    cloud: bool,
) -> std::result::Result<(), DomainStateError> {
    let current = cloud_call(
        state,
        json!({ "action": "projectSettings", "projectId": project_id }),
    )
    .await?;
    let mut settings = current
        .get("settings")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let wanted = if cloud {
        CloudBoxRemember::Cloud
    } else {
        CloudBoxRemember::Local
    };
    let wanted = serde_json::to_value(wanted).unwrap_or(Value::Null);
    if settings.get("remember") == Some(&wanted) {
        return Ok(());
    }
    if let Some(object) = settings.as_object_mut() {
        object.insert("remember".to_string(), wanted);
    }
    cloud_call(
        state,
        json!({ "action": "projectSettings", "projectId": project_id, "settings": settings }),
    )
    .await?;
    Ok(())
}

/// Replaces the draft's `runtimeSettings.cloudBox` (`None` removes it), keeping the rest.
fn write_draft_picks(
    state: &AppState,
    session: &Value,
    picks: Option<&DraftCloudBox>,
) -> std::result::Result<(), DomainStateError> {
    let project_id = value_text(session, "projectId")?;
    let session_id = value_text(session, "sessionId")?;
    let mut runtime_settings = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let current = runtime_settings
        .get(CLOUD_BOX_RUNTIME_SETTINGS_KEY)
        .cloned();
    match picks {
        Some(picks) => {
            let value = serde_json::to_value(picks).unwrap_or(Value::Null);
            if current.as_ref() == Some(&value) {
                return Ok(());
            }
            runtime_settings.insert(CLOUD_BOX_RUNTIME_SETTINGS_KEY.to_string(), value);
        }
        None => {
            if current.is_none() {
                return Ok(());
            }
            runtime_settings.remove(CLOUD_BOX_RUNTIME_SETTINGS_KEY);
        }
    }
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    update.insert("sessionId".to_string(), json!(session_id));
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    repository.update_session(&update)?;
    Ok(())
}

fn text_field(value: &Map<String, Value>, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The picker's choices as the draft keeps them, from `remember.cloudBox` (or `start.cloudBox`).
fn picks_from(
    params: Option<&Map<String, Value>>,
    current: Option<DraftCloudBox>,
) -> DraftCloudBox {
    let mut picks = current.unwrap_or_default();
    picks.pending = true;
    let Some(params) = params else {
        return picks;
    };
    if params.contains_key("provider") {
        picks.provider = text_field(params, "provider")
            .map(|provider| ghostex_gx_protocol::cloud_box::CloudProviderId::from_wire(&provider));
    }
    if params.contains_key("snapshotId") {
        picks.snapshot_id = text_field(params, "snapshotId");
    }
    if params.contains_key("size") {
        picks.size = text_field(params, "size");
    }
    if params.contains_key("reuseBoxId") {
        picks.reuse_box_id = text_field(params, "reuseBoxId");
    }
    if let Some(blank) = params.get("blank").and_then(Value::as_bool) {
        picks.blank = blank.then_some(true);
    }
    if let Some(worktree) = params.get("worktree").and_then(Value::as_bool) {
        picks.worktree = worktree.then_some(true);
    }
    picks
}

/// A tray pick: `remember.mode` is the segment; with Cloud Box the draft keeps its picker
/// choices, and leaving the segment drops them.
pub(crate) async fn remember_cloud_choice(
    state: &AppState,
    project: &Value,
    session: &Value,
    remember: &Map<String, Value>,
) -> std::result::Result<bool, DomainStateError> {
    let cloud = remember.get("mode").and_then(Value::as_str) == Some(MODE_CLOUD_BOX);
    let project_id = value_text(project, "projectId")?;
    if cloud_boxes_enabled(state) {
        // An older project without Cloud Box settings is left as it is until the user picks.
        remember_project_choice(state, &project_id, cloud).await?;
    }
    if cloud {
        let picks = picks_from(
            remember.get("cloudBox").and_then(Value::as_object),
            draft_picks(session),
        );
        write_draft_picks(state, session, Some(&picks))?;
    } else {
        write_draft_picks(state, session, None)?;
    }
    Ok(cloud)
}

/// `text` with the Boost that sends heavy work to the box, once. A command is left as it is: a
/// Boost never goes under one.
fn with_heavy_work_boost(text: &str) -> String {
    use ghostex_gx_chat_core::extras::boosts::{boost, boosts_in, toggle_boost};
    if text.trim_start().starts_with(['/', '!'])
        || boosts_in(text).iter().any(|(id, _)| id == HEAVY_WORK_BOOST)
    {
        return text.to_string();
    }
    match boost(HEAVY_WORK_BOOST) {
        Some(boost) => toggle_boost(text, boost.id, boost.label)
            .trim_end()
            .to_string(),
        None => text.to_string(),
    }
}

/// The first message of a Cloud Box draft: the chat starts on this computer and, beside it, the
/// box. Answers at once.
///
/// `users_own`: the user sent it from their own app, terminal or phone, not an agent that reads the
/// token file (`Principal::is_users_own_caller`). Only then is the project allowed on the boxes.
pub(crate) async fn start_cloud_box_move(
    state: &AppState,
    params: &Map<String, Value>,
    from_user: bool,
    users_own: bool,
) -> std::result::Result<(), DomainStateError> {
    let mut request = DraftMoveRequest::read_in_folder(params)?;
    let (project, mut session) = super::draft_worktree::read_draft_for_cloud_box(
        state,
        &request.project_id,
        &request.session_id,
    )?;
    if !cloud_boxes_enabled(state) {
        return Err(DomainStateError::bad_request(
            "Cloud Boxes is turned off. Turn it on in Settings › Extensions.",
        ));
    }
    if let Some(folder) = project.get("path").and_then(Value::as_str) {
        let (paths, folder) = (state.paths.clone(), folder.to_string());
        tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&paths).map_err(|error| error.to_string())?;
            crate::cloud_boxes::check_chat(&db, &folder)
        })
        .await
        .map_err(|_| DomainStateError::bad_request("Ghostex couldn't check this folder."))?
        .map_err(DomainStateError::bad_request)?;
    }
    let picks = picks_from(
        params
            .get("start")
            .and_then(|start| start.get("cloudBox"))
            .and_then(Value::as_object),
        draft_picks(&session),
    );
    request.text = with_heavy_work_boost(&request.text);
    if !super::draft_worktree::begin_cloud_box_move(
        &request.project_id,
        &request.session_id,
        "Starting the chat…".to_string(),
    ) {
        return Err(DomainStateError {
            code: "invalidState",
            message: "This chat is already starting.".to_string(),
        });
    }
    // The chat is one on this computer: nothing of the pick stays on it.
    if let Some(runtime) = session
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        runtime.remove(CLOUD_BOX_RUNTIME_SETTINGS_KEY);
    }
    if let (true, Some(folder)) = (users_own, project.get("path").and_then(Value::as_str)) {
        let (state, folder) = (state.clone(), folder.to_string());
        let draft = (request.project_id.clone(), request.session_id.clone());
        // A box that can't start holds nothing up: the agent's first command tries again and says why.
        tokio::task::spawn_blocking(move || {
            if let Err(message) =
                crate::cloud_boxes::begin_early_run(&state, &folder, picks.provider)
            {
                super::sessions::log_worktree_session_failure(
                    &state,
                    "draftCloudBoxNotStartedEarly",
                    &draft.0,
                    &draft.1,
                    &message,
                );
            }
        });
    }
    let state = state.clone();
    tokio::spawn(async move {
        let started = super::draft_worktree::start_moved_session(
            &state, &project, &request, &session, from_user,
        )
        .await;
        let status = match started {
            Ok(moved) => moved.done(),
            Err(error) => DraftMoveStatus::Failed {
                message: super::draft_worktree::user_message(error),
            },
        };
        let done = matches!(status, DraftMoveStatus::Done { .. });
        super::draft_worktree::end_cloud_box_move(&request.project_id, &request.session_id, status);
        if done {
            super::draft_worktree::close_cloud_box_draft_later(
                &state,
                &request.project_id,
                &request.session_id,
            )
            .await;
        }
    });
    Ok(())
}

#[cfg(test)]
mod offer_tests {
    use serde_json::{json, Value};

    #[test]
    fn the_bar_offers_cloud_box_once_cloud_boxes_is_in_use() {
        let fresh =
            json!([{"id": "local", "state": "connected"}, {"id": "boat", "state": "notConnected"}]);
        assert!(!super::offers_cloud_box(&fresh, &json!([]), false, false));
        assert!(super::offers_cloud_box(&fresh, &json!([{}]), false, false));
        assert!(super::offers_cloud_box(&fresh, &json!([]), true, false));
        assert!(super::offers_cloud_box(&fresh, &json!([]), false, true));
        let connected = json!([{"id": "instabox", "state": "connected"}]);
        assert!(super::offers_cloud_box(
            &connected,
            &Value::Null,
            false,
            false
        ));
    }
}
