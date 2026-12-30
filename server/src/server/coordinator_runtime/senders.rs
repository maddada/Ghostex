//! Who a message is from, and which coordinator a report goes to.

use super::*;

fn agent_names_from_projects(projects: &[Value]) -> HashMap<String, String> {
    crate::sidebar_hud::sidebar_agent_buttons_from_projects(projects)
        .as_array()
        .map(|agents| {
            agents
                .iter()
                .filter_map(|agent| {
                    let id = text(agent, "agentId");
                    let name = text(agent, "name");
                    (!id.is_empty() && !name.is_empty()).then_some((id, name))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Launcher display names by agent id ("Claude" for a custom Claude launcher), as the sidebar and
/// `ghostex agents types` show them.
pub(in crate::server) fn agent_names(repository: &DomainRepository<'_>) -> HashMap<String, String> {
    repository
        .with_project_metadata(agent_names_from_projects)
        .unwrap_or_else(|_| agent_names_from_projects(&[]))
}

pub(super) fn sender_for(
    state: &AppState,
    project: Option<&Value>,
    session: &Value,
    thread: &ThreadRecord,
    names: &HashMap<String, String>,
) -> MessageSender {
    session_sender(state, project, session, &thread.key(), names)
}

/// The sender block of a report about `key`'s session (a thread, or a lead's linked session).
pub(in crate::server) fn session_sender(
    state: &AppState,
    project: Option<&Value>,
    session: &Value,
    key: &SessionKey,
    names: &HashMap<String, String>,
) -> MessageSender {
    let presentation = project.map(|project| {
        crate::presentation::project_presentation_session(
            project,
            &crate::presentation::default_group_id(&key.0),
            session,
            &crate::presentation::now_iso(),
        )
    });
    let presented = presentation.as_ref().unwrap_or(session);
    let title = presented
        .get("displayTitle")
        .or_else(|| presented.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    MessageSender {
        agent_name: names
            .get(&text(session, "agentId"))
            .cloned()
            .unwrap_or_else(|| {
                let name = text(presented, "agentName");
                if name.is_empty() {
                    text(session, "agentId")
                } else {
                    name
                }
            }),
        title,
        session_id: key.1.clone(),
        agent_id: text(session, "agentId"),
        agent_session_id: session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        global_ref: crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &key.0,
            &key.1,
        ),
    }
}

/// Names any open In progress work items attached to a dead/crashed thread so its report tells
/// the coordinator right away that they dropped to Not being worked on (work-items review Card 9).
pub(super) async fn dropped_items_note_for_dead_thread(
    state: &Arc<AppState>,
    coordinator: &SessionKey,
    thread_key: &SessionKey,
) -> Option<String> {
    let paths = state.paths.clone();
    let coordinator = coordinator.clone();
    let thread_key = thread_key.clone();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let items = coordinators::list_work_items(&db, &coordinator).ok()?;
        let affected: Vec<String> = items
            .iter()
            .filter(|item| {
                item.dropped_at.is_none()
                    && item.finished_at.is_none()
                    && matches!(item.status.as_str(), "moving" | "blocked")
                    && item.has_thread(&thread_key.0, &thread_key.1)
            })
            .map(|item| {
                format!(
                    "{} {}",
                    item.reference(),
                    coordinators::short_work_title(&item.title, 60)
                )
            })
            .collect();
        if affected.is_empty() {
            return None;
        }
        let first_ref = affected[0].split(' ').next().unwrap_or("W1");
        Some(format!(
            "Work item(s) dropped to Not being worked on: {}. Attach a replacement thread (`ghostex coordinator item edit {first_ref} --thread <new-ref>`), ask the user (`item ask`), or drop it (`item drop {first_ref}`).",
            affected.join("; ")
        ))
    })
    .await
    .ok()
    .flatten()
}

pub(super) fn closed_sender(state: &AppState, thread: &ThreadRecord) -> MessageSender {
    MessageSender {
        title: thread
            .task
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect(),
        session_id: thread.session_id.clone(),
        global_ref: crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &thread.project_id,
            &thread.session_id,
        ),
        ..MessageSender::default()
    }
}

/// The key and words of what a waiting thread waits on, as its "waiting for an answer" report
/// names it.
pub(in crate::server) fn waiting_report_prompt(session: &Value) -> (String, String) {
    match coordinators::waiting_prompt(session) {
        Some(prompt) => (prompt.key, prompt.summary),
        None => (
            format!(
                "attention:{}",
                session
                    .pointer("/runtimeSettings/agentActivity/attentionEventId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            ),
            "It is waiting for someone to look at its screen (an approval or a prompt the chat cannot show).".to_string(),
        ),
    }
}

pub(in crate::server) fn coordinator_is_open(state: &AppState, coordinator: &SessionKey) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    if coordinators::is_session_retired_owner(&db, coordinator)
        || crate::coordinator_move::on_its_way(&db, coordinator).is_some()
    {
        return false;
    }
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&coordinator.0, &coordinator.1)
        .ok()
        .flatten()
        .is_some_and(|session| {
            matches!(
                effective_lifecycle_state(&session).as_str(),
                "running" | "sleeping"
            )
        })
}

/// Resolves the live coordinator that should receive a report/note for `coordinator`: returns
/// `Some(coordinator)` when open and unretired, `Some(successor)` when `coordinator` handed off
/// to a verified open successor on this computer, or `None` when closed/retired with no local
/// successor (never waking a closed copy).
pub(in crate::server) fn resolve_live_report_target_with_db(
    state: &AppState,
    db: &rusqlite::Connection,
    coordinator: &SessionKey,
) -> Option<SessionKey> {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let server_id = state.metadata.server_id.as_str();
    if coordinators::is_session_retired_owner(db, coordinator) {
        return coordinators::resolve_verified_successor(db, &repository, server_id, coordinator)
            .filter(|s| s.same_server)
            .map(|s| (s.project_id, s.session_id));
    }
    let open = repository
        .get_session(&coordinator.0, &coordinator.1)
        .ok()
        .flatten()
        .is_some_and(|session| {
            matches!(
                effective_lifecycle_state(&session).as_str(),
                "running" | "sleeping"
            )
        });
    if open {
        return Some(coordinator.clone());
    }
    coordinators::resolve_verified_successor(db, &repository, server_id, coordinator)
        .filter(|s| s.same_server)
        .map(|s| (s.project_id, s.session_id))
}

pub(in crate::server) fn resolve_live_report_target(
    state: &AppState,
    coordinator: &SessionKey,
) -> Option<SessionKey> {
    let db = open_gxserver_database(&state.paths).ok()?;
    resolve_live_report_target_with_db(state, &db, coordinator)
}
