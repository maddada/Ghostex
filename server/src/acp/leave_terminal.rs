//! Chats that still run in a terminal become Native by themselves while agents in the terminal are
//! hidden (`agentsInTerminal` is Rarely or Sometimes), each once it is idle.
//!
//! CDXC:Experience 2026-12-27 DECISION:
//! User, on chats already in a terminal when agents in the terminal are hidden: "native when idle", with "show line in chat transcript saying what happened. we need to confirm with user when toggles this setting that this will happen". So a chat is never stopped mid-work, one set to Terminal-based earlier moves too, and picking Daily later leaves the moved chats Native.
//! CDXC:Experience 2026-12-27 WHY:
//! The move restarts the agent, which ends its input box, and gxserver cannot see keys typed into a terminal attached on this computer. A chat therefore counts as in use while anything happened in it in the last two minutes or the text in its box changed in that time, and a box that cannot be read exactly (pictures, collapsed pastes, a dialog in its place) keeps its chat in the terminal rather than lose what is in it.
//! SEE-ALSO: packages/settings-catalog/src/agents_in_terminal.rs (the setting), channel.rs (`execute_switch_to_acp`, which calls [`prepare`], [`level_to_keep`] and [`write_line`]), session_chat_local_command.rs and joined_chat/dividers.rs (the line).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::channel::{self, SwitchOrigin, SwitchSafety};
use super::AcpApprovalLevel;
use crate::domain::{DomainRepository, DomainStateError};
use crate::logging::LogLevel;
use crate::server::AppState;
use crate::session_chat_draft_versions::{self as drafts, DraftVersion};
use crate::session_chat_local_command::SessionChatLocalCommand;
use crate::session_chat_send::SessionChatSendTarget;
use crate::storage::open_gxserver_database;

/// Clients report what they show, and sessions wake, in the first minute after a start.
const STARTUP_GRACE_MS: i64 = 90_000;
const LOOK_AGAIN_MS: i64 = 60_000;
/// Until the next few when a pass stopped at its limit.
const NEXT_FEW_MS: i64 = 10_000;
/// How long a chat, and the text in its input box, must have been left alone.
const UNUSED_FOR_MS: i64 = 120_000;
const RETRY_FAILED_MS: i64 = 60 * 60_000;
const RETRY_UNREAD_TEXT_MS: i64 = 10 * 60_000;
/// Running chats restart, so a computer with many moves only a few at a time.
const RESTARTS_PER_PASS: usize = 2;
/// Sleeping chats only change what they wake as.
const ASLEEP_PER_PASS: usize = 40;
const ASLEEP_PACING: Duration = Duration::from_millis(250);

const TEXT_NOT_READ: &str = "terminalTextNotRead";

type Key = (String, String);

fn wait_of(ms: i64) -> Duration {
    Duration::from_millis(crate::coordinators::test_scaled(ms).max(0) as u64)
}

pub(crate) fn start_leave_terminal_runtime(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut settings = crate::server::subscribe_shared_settings_changes();
    tokio::spawn(async move {
        tokio::select! {
            _ = shutdown.recv() => return,
            _ = tokio::time::sleep(wait_of(STARTUP_GRACE_MS)) => {}
        }
        let mut seen = Seen::default();
        loop {
            if agents_shown(&state) {
                seen = Seen::default();
                tokio::select! {
                    _ = shutdown.recv() => return,
                    changed = settings.changed() => {
                        if changed.is_err() {
                            return;
                        }
                    }
                }
                continue;
            }
            let more = pass(&state, &mut seen).await;
            let wait = wait_of(if more { NEXT_FEW_MS } else { LOOK_AGAIN_MS });
            tokio::select! {
                _ = shutdown.recv() => return,
                _ = tokio::time::sleep(wait) => {}
            }
        }
    });
}

fn agents_shown(state: &AppState) -> bool {
    crate::shared_settings_file::read_shared_settings_arc(&state.paths)
        .as_deref()
        .and_then(Value::as_object)
        .is_none_or(ghostex_settings_catalog::agents_in_terminal::shown)
}

/// What earlier passes learned, so a chat is not restarted on text still being typed and one that
/// could not move is not tried every minute.
#[derive(Default)]
struct Seen {
    /// The unsent text of a chat and since when it reads that way.
    text: HashMap<Key, (String, Instant)>,
    not_before: HashMap<Key, Instant>,
}

impl Seen {
    fn keep_only(&mut self, chats: &[Chat]) {
        let keys: HashSet<&Key> = chats.iter().map(|chat| &chat.key).collect();
        self.text.retain(|key, _| keys.contains(key));
        self.not_before.retain(|key, _| keys.contains(key));
    }

    fn waits(&self, key: &Key) -> bool {
        self.not_before
            .get(key)
            .is_some_and(|until| Instant::now() < *until)
    }

    fn retry_in(&mut self, key: &Key, ms: i64) {
        self.not_before
            .insert(key.clone(), Instant::now() + wait_of(ms));
    }

    /// Whether `text` has been in the chat's box, unchanged, for long enough.
    fn text_left_alone(&mut self, key: &Key, text: String) -> bool {
        match self.text.get(key) {
            Some((before, since)) if *before == text => since.elapsed() >= wait_of(UNUSED_FOR_MS),
            _ => {
                self.text.insert(key.clone(), (text, Instant::now()));
                false
            }
        }
    }
}

struct Chat {
    key: Key,
    session: Value,
    running: bool,
}

/// One look at every chat still in a terminal. Returns whether it stopped at its limit with chats
/// left to look at.
async fn pass(state: &Arc<AppState>, seen: &mut Seen) -> bool {
    let reader = state.clone();
    let chats = tokio::task::spawn_blocking(move || chats_in_terminal(&reader))
        .await
        .unwrap_or_default();
    seen.keep_only(&chats);
    let (mut restarts, mut asleep) = (RESTARTS_PER_PASS, ASLEEP_PER_PASS);
    let mut more = false;
    for chat in chats {
        if seen.waits(&chat.key) {
            continue;
        }
        let left = if chat.running {
            &mut restarts
        } else {
            &mut asleep
        };
        if *left == 0 {
            more = true;
            continue;
        }
        if !ready(state, &chat, seen).await {
            continue;
        }
        if agents_shown(state) {
            return false;
        }
        *left -= 1;
        let (project_id, session_id) = &chat.key;
        let moved = channel::execute_switch_to_acp(
            state,
            project_id,
            session_id,
            // The level is decided by `level_to_keep`, not by who asked.
            true,
            SwitchOrigin::LeavingTerminal,
            "settings",
            "server",
        )
        .await;
        if let Err(error) = moved {
            match error.code {
                "sessionBusy" => continue,
                TEXT_NOT_READ => seen.retry_in(&chat.key, RETRY_UNREAD_TEXT_MS),
                _ => seen.retry_in(&chat.key, RETRY_FAILED_MS),
            }
            channel::log(
                LogLevel::Warn,
                "acp.leaveTerminalFailed",
                json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "code": error.code,
                    "message": error.message,
                }),
            );
        }
        if !chat.running {
            tokio::time::sleep(ASLEEP_PACING).await;
        }
    }
    more
}

/// The chats this moves: agents with a native chat that still run (or would wake) in a terminal.
/// BLOCKING.
fn chats_in_terminal(state: &AppState) -> Vec<Chat> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let sessions = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .list_sessions_excluding_stopped(None)
        .unwrap_or_default();
    let mut chats: Vec<(String, Chat)> = sessions
        .into_iter()
        .filter_map(|session| {
            if super::session_is_acp(&session)
                || session.get("kind").and_then(Value::as_str) != Some("agent")
                || crate::agents::session_is_draft(&session)
                || channel::session_native_switch_family(&session).is_err()
            {
                return None;
            }
            let running = match crate::presentation::effective_lifecycle_state(&session).as_str() {
                "running" => true,
                "sleeping" => false,
                _ => return None,
            };
            let project_id = session.get("projectId")?.as_str()?.to_string();
            let session_id = session.get("sessionId")?.as_str()?.to_string();
            if launch_commands(&session).next().is_none()
                && !coordinates_or_is_thread(&db, &project_id, &session_id)
            {
                return None;
            }
            // A first message held back from the agent sits in its box on purpose.
            let first_message_held =
                crate::session_chat_first_message::read(&db, &project_id, &session_id).is_some_and(
                    |message| message.state != crate::session_chat_first_message::LEFT,
                );
            if first_message_held {
                return None;
            }
            let last_active = crate::presentation::last_active_at(&session);
            Some((
                last_active,
                Chat {
                    key: (project_id, session_id),
                    session,
                    running,
                },
            ))
        })
        .collect();
    chats.sort_by(|left, right| left.0.cmp(&right.0));
    chats.into_iter().map(|(_, chat)| chat).collect()
}

/// The commands Ghostex started this session's agent with. An agent the user typed into a plain
/// terminal by themselves has none: gxserver marks the row as that agent's, but the terminal is
/// still theirs.
fn launch_commands(session: &Value) -> impl Iterator<Item = &str> {
    [
        "/runtimeSettings/agentCommand",
        "/launchSettings/agentLaunchPlan/command",
        "/launchSettings/agentLaunchPlan/agentCommand",
        "/launchSettings/agentCommand",
    ]
    .into_iter()
    .filter_map(|path| session.pointer(path).and_then(Value::as_str))
    .filter(|command| !command.trim().is_empty())
}

fn coordinates_or_is_thread(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> bool {
    crate::coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some()
        || crate::coordinators::read_thread(db, project_id, session_id)
            .ok()
            .flatten()
            .is_some()
}

/// Whether anything happened in the chat in the last two minutes.
fn used_recently(session: &Value) -> bool {
    let quiet_ms = wait_of(UNUSED_FOR_MS).as_millis() as i64;
    let now = chrono::Utc::now().timestamp_millis();
    let recent = |at: &str| {
        chrono::DateTime::parse_from_rfc3339(at)
            .is_ok_and(|at| now - at.timestamp_millis() < quiet_ms)
    };
    recent(&crate::presentation::last_active_at(session))
        || session
            .pointer("/runtimeSettings/agentActivity/lastChangedAt")
            .and_then(Value::as_str)
            .is_some_and(recent)
}

/// Whether the chat can move now. The switch checks again under the session's lock; this look
/// keeps a chat that must wait from showing a switch that does not happen.
async fn ready(state: &AppState, chat: &Chat, seen: &mut Seen) -> bool {
    let (project_id, session_id) = (chat.key.0.as_str(), chat.key.1.as_str());
    if super::pending_switch::is_pending(project_id, session_id)
        || channel::is_switching(project_id, session_id)
    {
        return false;
    }
    if !chat.running {
        let resumes =
            crate::session_chat_queue_runtime::can_start_on_its_conversation(state, &chat.session)
                .await;
        if !resumes {
            seen.retry_in(&chat.key, RETRY_FAILED_MS);
        }
        return resumes;
    }
    if used_recently(&chat.session)
        || crate::coordinators::task_wait::detail(project_id, session_id).is_some()
        || crate::session_self_heal::daemon_lost(project_id, session_id)
        || crate::network_status::session_offline(&chat.session)
        || channel::check_session_safe_to_switch_now(state, project_id, session_id, &chat.session)
            .await
            != SwitchSafety::Safe
    {
        return false;
    }
    let Ok(target) = target_of(state, project_id, session_id).await else {
        return false;
    };
    match read_input_box(&target).await {
        InputBox::Empty => true,
        InputBox::Text(text) | InputBox::OnlyInEditor(text) => {
            seen.text_left_alone(&chat.key, text)
        }
        InputBox::Unreadable => false,
    }
}

async fn target_of(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<SessionChatSendTarget, DomainStateError> {
    let state = state.clone();
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    tokio::task::spawn_blocking(move || {
        crate::session_chat_send::resolve_session_chat_send_target(&state, &params, "leaveTerminal")
    })
    .await
    .map_err(|error| internal(error.to_string()))?
}

fn internal(message: String) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message,
    }
}

fn text_not_read(message: &str) -> DomainStateError {
    DomainStateError {
        code: TEXT_NOT_READ,
        message: message.to_string(),
    }
}

/// What the agent's input box holds.
#[derive(Debug, PartialEq, Eq)]
enum InputBox {
    Empty,
    /// Exactly this text.
    Text(String),
    /// More than the screen shows exactly (a wrapped line looks like two, and OpenCode's box has no
    /// reader): the agent hands the text over through its prompt editor. Carries what the screen
    /// shows, to tell whether it is still changing.
    OnlyInEditor(String),
    Unreadable,
}

async fn read_input_box(target: &SessionChatSendTarget) -> InputBox {
    if let Some(answer) = crate::pi_chat_actions::input_box_text(target).await {
        return match answer {
            Ok(text) if text.trim().is_empty() => InputBox::Empty,
            Ok(text) if holds_more_than_text(&text) => InputBox::Unreadable,
            Ok(text) => InputBox::Text(text),
            Err(_) => InputBox::Unreadable,
        };
    }
    let Some(agent) = crate::session_chat_composer::session_chat_composer_agent_id(&target.session)
    else {
        return InputBox::Unreadable;
    };
    let Some(screen) =
        crate::session_chat_send::capture_session_terminal_text_vt(&target.zmx_name).await
    else {
        return InputBox::Unreadable;
    };
    match input_box_on(&agent, &screen) {
        // An agent on another computer or user does not reach Ghostex's prompt editor.
        InputBox::OnlyInEditor(_)
            if crate::session_chat_send::session_chat_agent_command_is_user_hop(
                &target.session,
            ) =>
        {
            InputBox::Unreadable
        }
        read => read,
    }
}

fn input_box_on(agent: &str, screen: &str) -> InputBox {
    use crate::session_chat_composer::{
        detect_session_chat_composer_readiness, session_chat_composer_input,
        SessionChatComposerState,
    };
    let plain = crate::session_chat_options::strip_ansi_sgr(screen);
    let notice =
        crate::session_chat_notice::classify_session_chat_terminal_notice(Some(agent), &plain);
    let readiness = detect_session_chat_composer_readiness(Some(agent), screen, notice.as_ref());
    if readiness.state != SessionChatComposerState::Ready {
        return InputBox::Unreadable;
    }
    let Some(input) = session_chat_composer_input(agent, screen) else {
        return if agent == "opencode" {
            InputBox::OnlyInEditor(plain)
        } else {
            InputBox::Unreadable
        };
    };
    if input.attachments() > 0 || input.text_unreadable() {
        InputBox::Unreadable
    } else if input.text_is_empty() {
        InputBox::Empty
    } else if holds_more_than_text(&input.text) {
        InputBox::Unreadable
    } else if input.rows == 1
        && matches!(agent, "antigravity" | "claude" | "codex" | "hermes-agent")
    {
        InputBox::Text(input.text)
    } else {
        InputBox::OnlyInEditor(input.text)
    }
}

/// A picture or a long paste an agent shows as `[Image #1]` or `[Pasted text #1 +20 lines]`, whose
/// content only the running agent has.
fn holds_more_than_text(text: &str) -> bool {
    let text: String = text.split_whitespace().collect::<String>().to_lowercase();
    ["[image", "[paste"].iter().any(|mark| text.contains(mark))
}

/// The last step before the chat's flags change, under its switch lock: moves unsent terminal text
/// into the chat's draft, and makes the line [`write_line`] puts after the last message so far. An
/// error leaves the chat in its terminal.
pub(super) async fn prepare(
    state: &AppState,
    session: &Value,
    running: bool,
) -> Result<Option<SessionChatLocalCommand>, DomainStateError> {
    if running {
        if used_recently(session) {
            return Err(DomainStateError {
                code: "sessionBusy",
                message: "The chat was used a moment ago.".to_string(),
            });
        }
        keep_unsent_text(state, session).await?;
    }
    let session = session.clone();
    tokio::task::spawn_blocking(move || {
        crate::session_chat_local_command::prepare_moved_to_chat(&session)
    })
    .await
    .map_err(|error| internal(error.to_string()))
}

async fn keep_unsent_text(state: &AppState, session: &Value) -> Result<(), DomainStateError> {
    let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let target = target_of(state, id("projectId"), id("sessionId")).await?;
    let (text, version, saved_prompt) = match read_input_box(&target).await {
        InputBox::Empty => return Ok(()),
        InputBox::Unreadable => {
            return Err(text_not_read(
                "The text in the terminal's input box could not be read.",
            ));
        }
        InputBox::Text(text) => (text, None, None),
        InputBox::OnlyInEditor(_) => {
            let agent = crate::session_chat_follower::session_chat_agent_for_session(session);
            let captured = crate::session_chat_send::capture_session_chat_terminal_draft(
                &state.paths.app_state_dir,
                &target.project_id,
                &target.session_id,
                &target.zmx_name,
                agent.as_deref(),
            )
            .await
            .map_err(|message| text_not_read(&message))?;
            let Some(prompt_id) = captured.prompt_id else {
                return Ok(());
            };
            // Saved Prompts still has the text when this fails.
            let text = captured
                .content
                .ok_or_else(|| text_not_read("The terminal's text came back empty."))?;
            (
                text,
                captured.draft_version,
                captured.created.then_some(prompt_id),
            )
        }
    };
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let db =
            open_gxserver_database(&state.paths).map_err(|error| internal(error.to_string()))?;
        add_to_draft(&db, &target.project_id, &target.session_id, &text, version)?;
        if let Some(prompt_id) = saved_prompt {
            let mut params = Map::new();
            params.insert("promptId".to_string(), json!(prompt_id));
            let _ = DomainRepository::new(&db, state.metadata.server_id.as_str())
                .delete_stashed_prompt(&params);
        }
        Ok(())
    })
    .await
    .map_err(|error| internal(error.to_string()))?
}

/// Puts the terminal's text into the chat's draft, under what is typed there already.
fn add_to_draft(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
    version: Option<DraftVersion>,
) -> Result<(), DomainStateError> {
    let typed = drafts::read(db, project_id, session_id)?
        .filter(|draft| !draft.parked && !draft.content.trim().is_empty());
    let new_version = || match version {
        Some(version) => Ok(version),
        None => {
            crate::session_chat_draft_handoffs::returned_version(db, project_id, session_id, text)
        }
    };
    let (content, version) = match typed {
        None => (text.to_string(), new_version()?),
        // An earlier try that could not restart the chat saved it already.
        Some(draft) if draft.content == text || draft.content.ends_with(&format!("\n\n{text}")) => {
            return Ok(());
        }
        Some(draft) => (
            // The draft comes first and unchanged: a chat box takes in a text that starts with
            // what it holds (`adopt_gxserver_draft` in gx-chat-core composer/draft_sync.rs).
            format!("{}\n\n{text}", draft.content),
            match draft.version {
                Some(version) => DraftVersion {
                    revision: version.revision + 1,
                    ..version
                },
                None => new_version()?,
            },
        ),
    };
    let saved = drafts::save(
        db,
        project_id,
        session_id,
        drafts::RESTORED_DRAFT_CLIENT_ID,
        &content,
        &version,
    )?;
    if saved.content != content {
        return Err(text_not_read(
            "The chat's draft changed while the terminal's text was added to it.",
        ));
    }
    Ok(())
}

/// The mode the terminal runs in, with Manual, Plan and any mode Native has no name for as Ask.
/// `None` when the agent does not say.
pub(super) fn terminal_level(
    family: &str,
    selection: &crate::session_chat_options::SessionChatDetectedSelection,
) -> Option<AcpApprovalLevel> {
    let says = match family {
        "claude" | "grok" => selection.mode.is_some(),
        "codex" => selection.permissions.is_some(),
        _ => false,
    };
    channel::terminal_approval_level(family, selection).or(says.then_some(AcpApprovalLevel::Ask))
}

/// The level a running chat must keep because its Native start would use another one.
///
/// CDXC:Permissions 2026-12-27 WHY:
/// Nobody picks a level when a chat moves by itself, and the level settings may have changed since its terminal started. Following them could let an agent that asked before every command stop asking. So the chat keeps the mode its terminal was in, and an agent that does not say its mode starts in Ask unless Ghostex started it with its skip-permissions switch. Pi and OMP never ask in a terminal, so nothing widens for them. A sleeping chat keeps following the settings, as its terminal would have on waking.
pub(super) fn level_to_keep(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
    family: &str,
    terminal: Option<AcpApprovalLevel>,
) -> Option<AcpApprovalLevel> {
    let native = crate::agents::native_starting_level(project, session, settings)
        .unwrap_or(AcpApprovalLevel::Ask);
    match terminal {
        Some(level) => (level != native).then_some(level),
        None if native == AcpApprovalLevel::Ask
            || matches!(family, "pi" | "omp")
            || launch_commands(session).any(super::approval::command_has_accept_all_flag) =>
        {
            None
        }
        None => Some(AcpApprovalLevel::Ask),
    }
}

/// Puts the line into the chat, once it is Native.
pub(super) async fn write_line(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    line: SessionChatLocalCommand,
) {
    let (project, session) = (project_id.to_string(), session_id.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        crate::session_chat_local_command::persist_session_chat_local_command(
            &project, &session, &line,
        )
    })
    .await;
    crate::session_chat_follower::request_session_chat_resnapshot(state, project_id, session_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_send::test_terminal::{self, TestTerminal};

    /// The chat's draft after `keep_unsent_text`, with `input` in Claude's box.
    async fn keep(
        state: &AppState,
        session: &Value,
        terminal: TestTerminal,
    ) -> (Result<(), &'static str>, String) {
        let id = |key: &str| session[key].as_str().expect("id").to_string();
        let name = crate::zmx::provider_zmx_session_name(session).expect("zmx name");
        test_terminal::open(
            &name,
            TestTerminal {
                claude: true,
                ..terminal
            },
        );
        let kept = keep_unsent_text(state, session)
            .await
            .map_err(|error| error.code);
        assert_eq!(test_terminal::terminal(&name).writes, Vec::<String>::new());
        let db = open_gxserver_database(&state.paths).expect("db");
        let draft = drafts::read(&db, &id("projectId"), &id("sessionId"))
            .expect("draft")
            .map(|draft| draft.content)
            .unwrap_or_default();
        (kept, draft)
    }

    fn typed(input: &str) -> TestTerminal {
        TestTerminal {
            input: input.to_string(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn unsent_terminal_text_joins_the_draft_and_an_unreadable_box_keeps_its_chat() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = crate::server::tests::helpers::test_app_state(
            crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf())),
        );
        let session = {
            let db = open_gxserver_database(&state.paths).expect("db");
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let project = repository
                .create_project(
                    json!({ "name": "Moves", "path": temp.path() })
                        .as_object()
                        .unwrap(),
                )
                .expect("project");
            repository
                .create_session(
                    json!({
                        "projectId": project["projectId"], "kind": "agent", "agentId": "claude",
                        "title": "Moves", "lifecycleState": "running",
                        "runtimeSettings": { "agentName": "claude" },
                    })
                    .as_object()
                    .unwrap(),
                    false,
                )
                .expect("session")
        };

        assert_eq!(
            keep(&state, &session, typed("")).await,
            (Ok(()), String::new())
        );
        assert_eq!(
            keep(&state, &session, typed("fix the login page")).await,
            (Ok(()), "fix the login page".to_string())
        );
        let joined = "fix the login page\n\nand the logout button".to_string();
        // Twice: a restart that failed after the text was kept is tried again later.
        for _ in 0..2 {
            assert_eq!(
                keep(&state, &session, typed("and the logout button")).await,
                (Ok(()), joined.clone())
            );
        }
        let unreadable = [
            typed("[Image #1] why is this red"),
            typed("[Pasted text #1 +20 lines]"),
            TestTerminal {
                screen: Some(None),
                ..Default::default()
            },
        ];
        for terminal in unreadable {
            assert_eq!(
                keep(&state, &session, terminal).await,
                (Err(TEXT_NOT_READ), joined.clone())
            );
        }
    }
}
