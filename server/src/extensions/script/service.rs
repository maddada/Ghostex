//! The gxserver side of the script engines: answering their requests (ai.quick, session reads),
//! rendering slots for the sessions there are, running `ghostex extensions dev` folders, hearing
//! turn ends and sent messages, and telling clients when `chatExtensions` changed.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde_json::{json, Value};

use super::engine::{Command, Outgoing};
use crate::extensions::{
    read_manifest, read_store, write_store, ExtensionError, ExtensionKind, ExtensionPermission,
    ExtensionResult,
};
use crate::server::AppState;

/// How often a dev folder is checked for saved changes.
pub(in crate::extensions) const DEV_POLL: Duration = Duration::from_millis(800);
/// The most files a dev folder's change check looks at.
const DEV_FILES_MAX: usize = 5_000;

fn host(state: &AppState) -> &super::ScriptHost {
    state.extension_registry.scripts()
}

/// Starts the engines of the enabled script extensions and the loops that serve them.
pub(crate) fn start(state: Arc<AppState>) {
    let scripts = host(&state).clone();
    if let Some(mut outgoing) = scripts.take_outgoing() {
        let state = state.clone();
        tokio::spawn(async move {
            while let Some(message) = outgoing.recv().await {
                handle_outgoing(&state, message);
            }
        });
    }
    {
        let state = state.clone();
        let changed = scripts.changed.clone();
        tokio::spawn(async move {
            loop {
                changed.notified().await;
                tokio::time::sleep(Duration::from_millis(150)).await;
                publish_chat_extensions(&state);
            }
        });
    }
    {
        let state = state.clone();
        tokio::spawn(async move { watch_sessions(state).await });
    }
    let state = (*state).clone();
    std::thread::spawn(move || {
        let started = host(&state).sync(&state.extension_registry);
        for id in started {
            render_extension(&state, &id);
        }
        host(&state).changed.notify_one();
    });
}

/// After an install, uninstall or switch: an install restarts the extension's engine with its new
/// code; every change starts and stops engines to match.
pub(crate) fn after_extensions_changed(state: &AppState, restart: Option<&str>) {
    let state = state.clone();
    let restart = restart.map(str::to_string);
    std::thread::spawn(move || {
        let scripts = host(&state);
        if let Some(id) = restart.as_deref().filter(|id| !scripts.is_dev(id)) {
            scripts.stop(id);
        }
        for id in scripts.sync(&state.extension_registry) {
            render_extension(&state, &id);
        }
        scripts.changed.notify_one();
    });
}

fn handle_outgoing(state: &AppState, message: Outgoing) {
    match message {
        Outgoing::Request {
            extension,
            generation,
            id,
            kind,
            payload,
        } => {
            let state = state.clone();
            tokio::spawn(async move {
                let result = answer_request(&state, &extension, &kind, &payload).await;
                if let Some(engine) = host(&state).engine_of(&extension, generation) {
                    engine.send(Command::Resolve { id, result });
                }
            });
        }
        Outgoing::Refresh {
            extension,
            generation,
            session,
        } => {
            if host(state).engine_of(&extension, generation).is_none() {
                return;
            }
            let state = state.clone();
            std::thread::spawn(move || {
                let changed = match session {
                    Some(session) => host(&state).render_session(&extension, &session, None),
                    None => render_extension(&state, &extension),
                };
                if changed {
                    host(&state).changed.notify_one();
                }
            });
        }
        Outgoing::Rendered {
            extension,
            generation,
            slot,
            session,
            outcome,
        } => {
            if host(state).apply_render(&extension, generation, &slot, &session, outcome) {
                host(state).changed.notify_one();
            }
        }
        Outgoing::Stopped {
            extension,
            generation,
            reason,
        } => {
            if host(state).engine_of(&extension, generation).is_none() {
                return;
            }
            host(state).note_failed(&extension, &reason);
            if !host(state).is_dev(&extension) {
                let state = state.clone();
                tokio::task::spawn_blocking(move || switch_off(&state, &extension, &reason));
            }
        }
    }
}

/// Turns an installed extension off with the reason Settings shows.
fn switch_off(state: &AppState, id: &str, reason: &str) {
    let registry = &state.extension_registry;
    let Ok(_guard) = registry.lock() else {
        return;
    };
    let Ok(mut store) = read_store(&registry.store_file) else {
        return;
    };
    if let Some(entry) = store.get_mut(id) {
        entry.enabled = false;
        entry.disabled_reason = Some(reason.to_string());
        let _ = write_store(&registry.store_file, &store);
    }
}

async fn answer_request(
    state: &AppState,
    id: &str,
    kind: &str,
    payload: &Value,
) -> Result<Value, String> {
    let registry = state.extension_registry.clone();
    let lookup_id = id.to_string();
    let grants =
        tokio::task::spawn_blocking(move || registry.scripts().grants(&registry, &lookup_id))
            .await
            .unwrap_or_default();
    let needs = |permission: ExtensionPermission| {
        if grants.contains(&permission) {
            Ok(())
        } else {
            Err(super::refusals::refusal(permission))
        }
    };
    match kind {
        "ai.quick" => {
            needs(ExtensionPermission::AiQuick)?;
            let prompt = payload["prompt"].as_str().unwrap_or_default();
            let title = format!("The {id} extension");
            super::quick::ask(state, prompt, &title)
                .await
                .map(Value::String)
        }
        "session" => {
            needs(ExtensionPermission::ChatRead)?;
            let reference = payload["session"].as_str().unwrap_or_default().to_string();
            let state = state.clone();
            tokio::task::spawn_blocking(move || session_info(&state, &reference))
                .await
                .map_err(|error| error.to_string())?
        }
        other => Err(format!("Unknown request {other}.")),
    }
}

/// `{title, agent, project, lastReply}` of a session.
fn session_info(state: &AppState, reference: &str) -> Result<Value, String> {
    let (project_id, session_id) = reference
        .split_once(':')
        .ok_or_else(|| "A session is <projectId>:<sessionId>.".to_string())?;
    let session = crate::switch_requests::lookup_session(state, project_id, session_id)
        .ok_or_else(|| format!("No session {reference}."))?;
    Ok(json!({
        "title": session_title(&session),
        "agent": crate::session_chat_composer::session_chat_composer_agent_id(&session)
            .or_else(|| session.get("agentId").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default(),
        "project": crate::switch_requests::lookup_project_name(state, project_id).unwrap_or_default(),
        "lastReply": last_reply(&session),
    }))
}

fn session_title(session: &Value) -> String {
    ["primaryTitle", "displayTitle", "title"]
        .iter()
        .find_map(|key| {
            session
                .get(*key)
                .and_then(Value::as_str)
                .filter(|title| !title.trim().is_empty())
        })
        .unwrap_or_default()
        .to_string()
}

fn last_reply(session: &Value) -> String {
    crate::notification_feed::body::newest_reply_markdown(session)
        .or_else(|| crate::notification_feed::body::last_assistant_message_text(session))
        .unwrap_or_default()
}

/// What a session's slots are drawn for; a change re-renders them.
fn session_input(session: &Value) -> String {
    format!(
        "{}\u{1}{}",
        session_title(session),
        session
            .get("agentId")
            .and_then(Value::as_str)
            .unwrap_or_default()
    )
}

fn session_ref(session: &Value) -> Option<String> {
    Some(format!(
        "{}:{}",
        session.get("projectId")?.as_str()?,
        session.get("sessionId")?.as_str()?
    ))
}

/// Renders an extension's slots for every session there is. Returns whether anything changed.
pub(crate) fn render_extension(state: &AppState, id: &str) -> bool {
    let scripts = host(state);
    if !scripts.has_slots(id) {
        return false;
    }
    let Ok(snapshot) = crate::extensions::ext_api::presentation_snapshot(state) else {
        return false;
    };
    let mut changed = false;
    for session in snapshot["sessions"].as_array().into_iter().flatten() {
        if let Some(reference) = session_ref(session) {
            changed |= scripts.render_session(id, &reference, Some(session_input(session)));
        }
    }
    changed
}

/// New and renamed sessions get their slots; removed ones lose them; a session whose agent stops
/// working ends a turn (`reply.done`).
async fn watch_sessions(state: Arc<AppState>) {
    let mut hub = state.event_hub.subscribe();
    let mut activities: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    loop {
        let frame = match hub.recv().await {
            Ok(frame) => frame,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        };
        let frame: &Value = &frame;
        if frame["type"] != "presentationDelta" {
            continue;
        }
        let delta = &frame["delta"];
        // Each session's last published activity, kept even while no extension runs, so the first
        // turn end after one starts is heard.
        if delta["type"] == "sessionPresentationChanged" {
            if let Some(reference) = session_ref(&delta["session"]) {
                let activity = delta["session"]["activity"].as_str().unwrap_or("idle");
                let previous = activities.insert(reference.clone(), activity.to_string());
                if ends_turn(previous.as_deref(), &delta["session"]) && host(&state).any_running() {
                    emit_reply_done(&state, reference);
                }
            }
        } else if delta["type"] == "sessionRemoved" {
            activities.remove(&format!(
                "{}:{}",
                delta["projectId"].as_str().unwrap_or_default(),
                delta["sessionId"].as_str().unwrap_or_default()
            ));
        }
        if !host(&state).any_running() {
            continue;
        }
        match delta["type"].as_str() {
            Some("sessionPresentationChanged") => {
                let session = &delta["session"];
                let Some(reference) = session_ref(session) else {
                    continue;
                };
                let input = session_input(session);
                let ids: Vec<String> = host(&state)
                    .running_ids()
                    .into_iter()
                    .filter(|id| {
                        host(&state).has_slots(id)
                            && host(&state).needs_render(id, &reference, &input)
                    })
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                let state = (*state).clone();
                std::thread::spawn(move || {
                    let mut changed = false;
                    for id in ids {
                        changed |=
                            host(&state).render_session(&id, &reference, Some(input.clone()));
                    }
                    if changed {
                        host(&state).changed.notify_one();
                    }
                });
            }
            Some("sessionRemoved") => {
                let reference = format!(
                    "{}:{}",
                    delta["projectId"].as_str().unwrap_or_default(),
                    delta["sessionId"].as_str().unwrap_or_default()
                );
                if host(&state).forget_session(&reference) {
                    host(&state).changed.notify_one();
                }
            }
            _ => {}
        }
    }
}

/// Sends an event to every running extension the user let read chats.
fn emit_to_readers(state: &AppState, name: &'static str, payload: Value) {
    let scripts = host(state);
    for id in scripts.running_ids() {
        if !scripts
            .grants(&state.extension_registry, &id)
            .contains(&ExtensionPermission::ChatRead)
        {
            continue;
        }
        if let Some(target) = scripts.target(&state.extension_registry, &id) {
            target.engine.send(Command::Emit {
                name,
                payload: payload.clone(),
            });
        }
    }
}

/// Whether a published session change ends its agent's turn: it was working and now isn't, and it
/// isn't stopping to ask (an approval or a question waits on the user).
///
/// CDXC:Extensions 2026-12-09 WHY:
/// `reply.done` first came from the hook route (agent_http.rs), but native chat sessions (the native hosts, ACP, Codex app-server) and hook-free watchers end turns elsewhere, so Follow-ups never heard a native session's reply. Every source's activity change reaches clients through one sessionPresentationChanged delta, so the turn end is read there, once per working-to-not-working step, whatever recorded it, and a hook and a native host reporting the same turn give one event.
fn ends_turn(previous: Option<&str>, session: &Value) -> bool {
    previous == Some("working")
        && session["activity"].as_str() != Some("working")
        && session["awaitingApproval"].as_bool() != Some(true)
        && session["pendingQuestionCount"].as_u64().unwrap_or(0) == 0
}

/// `reply.done` with the agent's last reply, to the extensions allowed to read chats.
fn emit_reply_done(state: &AppState, reference: String) {
    let state = state.clone();
    std::thread::spawn(move || {
        // The turn can end just before the reply is read from the transcript.
        std::thread::sleep(Duration::from_millis(1_500));
        let Some((project_id, session_id)) = reference.split_once(':') else {
            return;
        };
        let Some(session) = crate::switch_requests::lookup_session(&state, project_id, session_id)
        else {
            return;
        };
        emit_to_readers(
            &state,
            "reply.done",
            json!({ "session": reference, "reply": last_reply(&session) }),
        );
    });
}

/// `message.sent` when the user sends a chat message (`sendSessionChatMessage` with text).
pub(crate) fn observe_message_sent(state: &AppState, body: &Value) {
    if !host(state).any_running() {
        return;
    }
    let params = body.get("params").unwrap_or(body);
    if params.get("key").is_some() {
        return;
    }
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    if text("text").trim().is_empty()
        || text("projectId").is_empty()
        || text("sessionId").is_empty()
    {
        return;
    }
    emit_to_readers(
        state,
        "message.sent",
        json!({
            "session": format!("{}:{}", text("projectId"), text("sessionId")),
            "text": text("text"),
        }),
    );
}

/// Tells every client the whole `chatExtensions` map. Inside the presentation sequencer, so it is
/// ordered with the snapshots clients get (like `extensionPanelsChanged`).
pub(crate) fn publish_chat_extensions(state: &AppState) {
    let Ok(_sequence) = crate::server::presentation_delta::lock_presentation_event_sequence(state)
    else {
        return;
    };
    state.event_hub.broadcast(json!({
        "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "type": ghostex_gx_protocol::chat_extension::CHAT_EXTENSIONS_CHANGED_EVENT_TYPE,
        "chatExtensions": host(state).chat_extensions_value(),
    }));
}

/// Adds `chatExtensions` to a presentation snapshot while a script extension runs (absent
/// otherwise, which every client reads as "none").
pub(crate) fn insert_chat_extensions_presentation_payload(snapshot: &mut Value, state: &AppState) {
    if !host(state).any_running() {
        return;
    }
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert(
            "chatExtensions".to_string(),
            host(state).chat_extensions_value(),
        );
    }
}

// ---- ghostex extensions dev ----

/// A cheap fingerprint of a folder's files (names, sizes, change times).
pub(in crate::extensions) fn folder_fingerprint(folder: &Path) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut stack = vec![folder.to_path_buf()];
    let mut files = 0;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            if name == "node_modules" || name == ".git" {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                stack.push(entry.path());
                continue;
            }
            files += 1;
            if files > DEV_FILES_MAX {
                return hasher.finish();
            }
            entry.path().hash(&mut hasher);
            metadata.len().hash(&mut hasher);
            metadata.modified().ok().hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// `ghostex extensions dev <folder>`: runs a script extension's folder in place (marked Dev),
/// reloading it when a file changes and keeping the last good version when the new one fails.
/// A sidebar extension's folder goes into its installed copy instead (sidebar_dev.rs).
pub(crate) fn run_dev_folder(state: &AppState, folder: &str) -> ExtensionResult<Value> {
    let folder = std::fs::canonicalize(folder).map_err(|error| {
        ExtensionError::bad_request(format!("Could not open {folder}: {error}"))
    })?;
    let manifest = read_manifest(&folder, None)?;
    if manifest.kind == Some(ExtensionKind::Sidebar) {
        return crate::extensions::sidebar_dev::run(state, &manifest, folder);
    }
    if manifest.kind != Some(ExtensionKind::Script) {
        return Err(ExtensionError::bad_request(
            "Only script and sidebar extensions reload from their folder. Install other kinds with `ghostex extensions install-local`.",
        ));
    }
    let id = manifest.name.clone();
    let scripts = host(state);
    let already_watched = scripts.dev_folder(&id).as_deref() == Some(folder.as_path());
    scripts.register_dev(&id, folder.clone());
    if let Err(error) = scripts.start(
        &state.extension_registry,
        &id,
        manifest.clone(),
        folder.clone(),
        true,
    ) {
        scripts.unregister_dev(&id);
        return Err(ExtensionError::bad_request(format!(
            "{} didn't start: {error}",
            manifest.title
        )));
    }
    render_extension(state, &id);
    scripts.changed.notify_one();
    if !already_watched {
        let state = state.clone();
        let (id, folder) = (id.clone(), folder.clone());
        std::thread::spawn(move || watch_dev_folder(state, id, folder));
    }
    Ok(json!({
        "id": id,
        "title": manifest.title,
        "folder": folder.to_string_lossy(),
        "actions": manifest.contributes.as_ref().map(|c| c.actions.iter().map(|a| a.id.clone()).collect::<Vec<_>>()).unwrap_or_default(),
        "slots": manifest.contributes.as_ref().map(|c| c.slots.iter().map(|s| s.id.clone()).collect::<Vec<_>>()).unwrap_or_default(),
        "dev": true,
    }))
}

/// Stops running a dev folder; an installed copy of the same extension starts again.
pub(crate) fn stop_dev_folder(state: &AppState, id: &str) -> ExtensionResult<Value> {
    if state.extension_registry.set_dev_sidebar(id, None).is_some() {
        return Ok(json!({ "id": id, "stopped": true }));
    }
    if !host(state).unregister_dev(id) {
        return Err(ExtensionError::not_found(format!(
            "{id} isn't running from a folder."
        )));
    }
    after_extensions_changed(state, None);
    Ok(json!({ "id": id, "stopped": true }))
}

fn watch_dev_folder(state: AppState, id: String, folder: PathBuf) {
    let scripts = host(&state).clone();
    let mut last = folder_fingerprint(&folder);
    loop {
        std::thread::sleep(DEV_POLL);
        if scripts.dev_folder(&id).as_deref() != Some(folder.as_path()) {
            return;
        }
        let now = folder_fingerprint(&folder);
        if now == last {
            continue;
        }
        last = now;
        let started = read_manifest(&folder, Some(&id))
            .map_err(|error| error.message)
            .and_then(|manifest| {
                scripts.start(
                    &state.extension_registry,
                    &id,
                    manifest,
                    folder.clone(),
                    true,
                )
            });
        match started {
            Ok(()) => {
                scripts.logs.push(&id, "info", "Reloaded after a change.");
                render_extension(&state, &id);
                scripts.changed.notify_one();
            }
            Err(error) => scripts.logs.push(
                &id,
                "error",
                &format!("The change didn't load, so the last good version keeps running: {error}"),
            ),
        }
    }
}
