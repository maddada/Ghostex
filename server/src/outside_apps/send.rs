//! Handing an app's message to a chat, and holding it while the chat can't take it.
//!
//! An app's text never goes into a chat's own queue: gxserver keeps it here, and gives it over in
//! one step with looking at the chat. It waits while the chat works, starts or shows a question or
//! a permission prompt, and it waits for the user's yes when the chat acts without asking (or
//! nobody can tell). Whatever ends the app's right to send ends its messages here too: every look
//! starts with the app as it is now.
//!
//! CDXC:OutsideApps 2026-12-30 WHY:
//! A queued message would go out later, when the chat may skip permissions that it still asked for when the message came. So what counts is the mode at the moment the text is handed over: a Native chat's agent is asked for it, a terminal's own mode line is read from the same screen the text is typed on, and what a chat was started with, or last reported, counts as unknown.
//! A send has more ways out than those two (OpenCode's own server, Pi's and DeepSeek's channels, boxes, Claude cloud), and none of the others looks at the chat. So `may_go_on` stands before all of them and refuses by default: without the user's yes only a Native chat and Claude Code's screen go on, each to its own closer look. A chat whose approvals Autopilot answers counts as one that doesn't ask, because nobody asks the user there.
//! One thing may go to a chat twice, on purpose: when Claude Code is restarted before it recorded a message it had accepted, Ghostex's own host gives it that message once more (acp/driver_claude/unrecorded.rs), an app's too. It is the turn that was already accepted, and without this a crash would lose it.
//! SEE-ALSO: server/src/session_chat_queue_runtime/send.rs (`SessionChatMessageSource::OutsideApp`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};
use serde_json::{json, Value};

use super::reach::Reach;
use super::service::now_ms;
use super::store::{Level, OutsideApp};
use super::tools::still_in;
use super::visits::{ask_again, NotNow};
use crate::domain::DomainStateError;
use crate::security::{ActionRequest, Principal, SessionRole};
use crate::server::AppState;
use crate::session_chat_options::{SessionChatOptionEvidence, SessionChatTerminalDetection};
use crate::session_chat_queue_runtime::{
    send_session_chat_message_internal, SessionChatMessageSource,
};
use crate::session_chat_send::SessionChatSendTarget;
use crate::session_chat_send_wake::WakeOutcome;

/// How many messages of one app wait at the same time.
const WAITING_MAX: usize = 3;
const STARTS_AN_HOUR: usize = 10;
/// How long one waits, and how long its end can be asked for after that.
const WAITS_MS: i64 = 10 * 60 * 1000;
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How long a call watches a message before it answers "waiting".
const WATCHES: Duration = Duration::from_secs(5);
/// After "Don't send" nothing of that app goes to that chat for so long.
const NO_COUNTS_MS: i64 = 10 * 60 * 1000;
/// The longest text the user is asked to allow: they have to read it whole.
const TO_ALLOW_MAX: usize = 4_000;

const NOT_CONFIRMED: &str = "The chat didn't confirm it. Read the chat before you send it again.";

const RESUME: &str = "outsideAppMessage";
/// A chat that has to be asked for the user's yes first.
const NEEDS_YES: &str = "outsideAppNeedsYes";
/// A chat that doesn't take the text right now.
const NOT_NOW: &str = "outsideAppNotNow";
/// The message is over: the app may not send there any more, or the chat never takes it.
const OVER: &str = "outsideAppOver";
/// What a send answers when nothing of the text left Ghostex yet, so it may be tried again. Every
/// other error may come after some of it was typed.
const NOTHING_SENT: [&str; 5] = [
    NOT_NOW,
    crate::session_chat_send_wake::SESSION_CHAT_SESSION_STARTING,
    crate::session_chat_send_wake::SESSION_CHAT_AGENT_BUSY,
    crate::session_chat_send_wake::SESSION_CHAT_TERMINAL_DRAFT,
    "composerNotReady",
];

const WAITS_FOR_CHAT: &str = "It waits until the chat is free.";
const WAITS_FOR_PROMPT: &str = "The chat waits for an answer of the user. It goes in after that.";
const WAITS_FOR_DRAFT: &str = "The user is typing in the chat's terminal. It goes in after that.";
const WAITS_FOR_COMPUTER: &str =
    "The computer this app is connected to can't be reached. It goes in after that.";
const WAITS_FOR_YES: &str = "The user has to allow this message first: they were asked in Ghostex.";
const AFTER_A_NO: &str = "The user said no to a message of yours in this chat. Don't send there for the next 10 minutes.";
pub(super) const NO_MESSAGE: &str = "No such message. Messages are remembered for a few minutes.";
const LEFT_IN_BOX: &str =
    "It stands in the chat's input box, but wasn't sent. The user can send or delete it.";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stands {
    /// Why, for the app.
    Waiting(&'static str),
    Sent,
    /// It won't be sent, and why.
    Ended(String),
}

#[derive(Clone)]
struct Message {
    app_id: String,
    app_name: String,
    project_id: String,
    session_id: String,
    /// What goes into the chat, with Ghostex's label.
    text: String,
    /// The app's own words, for the user.
    words: String,
    until_ms: i64,
    stands: Stands,
    /// When it began to go in, which is before the chat's agent can have begun with it.
    sent_ms: i64,
    /// The card that asks the user, and whether they said yes.
    card: Option<String>,
    allowed: bool,
}

/// The apps' messages: those that wait, and for a while those that don't any more.
#[derive(Default)]
pub(crate) struct Messages {
    all: Mutex<HashMap<String, Message>>,
    /// When which app started a chat, for the last hour.
    starts: Mutex<Vec<(String, i64)>>,
    /// Which app the user said no to in which chat, and when.
    refused: Mutex<Vec<(String, (String, String), i64)>>,
}

impl Messages {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Message>> {
        self.all.lock().unwrap_or_else(|held| held.into_inner())
    }

    fn get(&self, id: &str) -> Option<Message> {
        self.lock().get(id).cloned()
    }

    fn of_card(&self, card: &str) -> Option<(String, Message)> {
        let all = self.lock();
        let mut held = all.iter();
        let (id, message) = held.find(|(_, one)| one.card.as_deref() == Some(card))?;
        Some((id.clone(), message.clone()))
    }

    fn set(&self, id: &str, change: impl FnOnce(&mut Message)) {
        if let Some(message) = self.lock().get_mut(id) {
            change(message);
        }
    }

    /// Changes how a message stands, unless it is over already: a look or a send that began before
    /// the user's no, or before the app was cut off, ends after it. Whether it still waited.
    fn while_it_waits(&self, id: &str, stands: Stands) -> bool {
        let mut all = self.lock();
        let message = all.get_mut(id);
        let Some(message) = message.filter(|one| matches!(one.stands, Stands::Waiting(_))) else {
            return false;
        };
        message.stands = stands;
        true
    }

    /// Counts a new chat of the app, unless it started too many lately.
    pub(super) fn may_start(&self, app_id: &str) -> bool {
        let (now, mut starts) = (
            now_ms(),
            self.starts.lock().unwrap_or_else(|e| e.into_inner()),
        );
        starts.retain(|(_, at)| now < at + 60 * 60 * 1000);
        let own = starts.iter().filter(|(id, _)| id == app_id).count();
        if own >= STARTS_AN_HOUR {
            return false;
        }
        starts.push((app_id.to_string(), now));
        true
    }

    fn note_no(&self, app_id: &str, chat: (String, String)) {
        let mut refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        refused.push((app_id.to_string(), chat, now_ms()));
    }

    /// Whether the user said no to this app in this chat before they were asked about `message`.
    fn is_after_a_no(&self, message: &Message) -> bool {
        message.card.is_none()
            && !message.allowed
            && self.was_refused(&message.app_id, &chat_of(message))
    }

    fn was_refused(&self, app_id: &str, chat: &(String, String)) -> bool {
        let mut refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        refused.retain(|(.., at)| now_ms() < at + NO_COUNTS_MS);
        refused.iter().any(|(id, of, _)| id == app_id && of == chat)
    }

    /// Takes the message in unless too many of its app wait already.
    fn take_in(&self, id: &str, message: Message, now: i64) -> bool {
        let mut all = self.lock();
        all.retain(|_, one| now < one.until_ms + WAITS_MS);
        let waits = |one: &&Message| {
            one.app_id == message.app_id && matches!(one.stands, Stands::Waiting(_))
        };
        if all.values().filter(waits).count() >= WAITING_MAX {
            return false;
        }
        all.insert(id.to_string(), message);
        true
    }
}

fn chat_of(message: &Message) -> (String, String) {
    (message.project_id.clone(), message.session_id.clone())
}

fn error(code: &'static str, message: &str) -> DomainStateError {
    DomainStateError {
        code,
        message: message.to_string(),
    }
}

/// Whether a level a Native chat's agent reports asks the user before it acts.
fn level_asks(level: Option<&str>) -> bool {
    matches!(level, Some("ask" | "auto-edits" | "auto"))
}

/// The message as it is held now and the chat it is for, when it may still go there.
async fn as_of_now(
    state: &AppState,
    id: uuid::Uuid,
    target: &SessionChatSendTarget,
) -> Result<(Message, Look), DomainStateError> {
    let over = |why: &str| error(OVER, why);
    let message = state.outside_apps.runtime.messages.get(&id.to_string());
    let message = message
        .filter(|message| matches!(message.stands, Stands::Waiting(_)))
        .filter(|message| {
            (&message.project_id, &message.session_id) == (&target.project_id, &target.session_id)
        })
        .ok_or_else(|| over("This message is over."))?;
    let (known, one) = (state.clone(), message.clone());
    let looked = move || look(&known, &one, LAST_WORD_WITHIN_MS);
    let looked = tokio::task::spawn_blocking(looked).await;
    let chat = looked.map_err(|_| error(NOT_NOW, WAITS_FOR_CHAT))?;
    let chat = chat.map_err(|not| match not {
        NotNow::Unasked => error(NOT_NOW, WAITS_FOR_COMPUTER),
        NotNow::Over(why) => over(&why),
    })?;
    Ok((message, chat))
}

/// The gate before every way a send can take. Without the user's yes only a Native chat and Claude
/// Code's screen pass, for a closer look of their own right before the text goes over.
pub(crate) async fn may_go_on(
    state: &AppState,
    id: uuid::Uuid,
    target: &SessionChatSendTarget,
) -> Result<(), DomainStateError> {
    let (message, chat) = as_of_now(state, id, target).await?;
    let row = &target.session;
    // Their first message makes the computer they run on, or goes to Claude's own servers.
    if crate::agentbox::pending_session_agentbox(row).is_some()
        || row["runtimeSettings"]["claudeCloud"].is_object()
    {
        return Err(error(OVER, "This chat doesn't take messages from apps."));
    }
    if chat.prompt_open {
        return Err(error(NOT_NOW, WAITS_FOR_PROMPT));
    }
    if chat.working {
        return Err(error(NOT_NOW, WAITS_FOR_CHAT));
    }
    let native = crate::acp::session_is_acp(row)
        || crate::acp::channel::live(&target.project_id, &target.session_id, "send").is_some();
    let agent = crate::session_chat_composer::session_chat_composer_agent_id(row)
        .or_else(|| crate::session_chat_follower::session_chat_agent_for_session(row));
    if message.allowed || passes_by_itself(&chat, native, agent.as_deref()) {
        Ok(())
    } else {
        Err(error(NEEDS_YES, WAITS_FOR_YES))
    }
}

/// Whether a chat may show by its own mode that it asks the user.
fn passes_by_itself(chat: &Look, native: bool, agent: Option<&str>) -> bool {
    !chat.coordinates && !chat.on_autopilot && (native || agent == Some("claude"))
}

/// Whether a Native chat takes an app's text now. Its agent answers for itself.
pub(crate) async fn native_takes(
    state: &AppState,
    id: uuid::Uuid,
    target: &SessionChatSendTarget,
) -> Result<(), DomainStateError> {
    let (message, chat) = as_of_now(state, id, target).await?;
    let (project, session) = (target.project_id.clone(), target.session_id.clone());
    let look = move || crate::acp::channel::channel_state_fresh(&project, &session);
    let host = tokio::task::spawn_blocking(look).await.ok().flatten();
    let host = host.ok_or_else(|| error(NOT_NOW, WAITS_FOR_CHAT))?;
    let asks = passes_by_itself(&chat, true, None);
    native_state_takes(&host, message.allowed, asks)
}

/// `asks`: nobody but the user answers what the chat asks.
fn native_state_takes(host: &Value, allowed: bool, asks: bool) -> Result<(), DomainStateError> {
    if !host["pendingPermission"].is_null() {
        return Err(error(NOT_NOW, WAITS_FOR_PROMPT));
    }
    if host["working"] != json!(false) {
        return Err(error(NOT_NOW, WAITS_FOR_CHAT));
    }
    if !allowed && !(asks && level_asks(host["approvalLevel"].as_str())) {
        return Err(error(NEEDS_YES, WAITS_FOR_YES));
    }
    Ok(())
}

/// The same for a terminal, from the screen the text is about to be typed on. Only Claude Code
/// shows its mode there all the time; every other agent counts as unknown.
pub(crate) async fn terminal_takes(
    state: &AppState,
    id: uuid::Uuid,
    target: &SessionChatSendTarget,
    screen: &SessionChatTerminalDetection,
    agent: Option<&str>,
) -> Result<(), DomainStateError> {
    let (message, chat) = as_of_now(state, id, target).await?;
    let asks = passes_by_itself(&chat, false, agent);
    screen_takes(screen, agent, message.allowed, asks)?;
    // Typing the text clears the input box first, also what the user is writing in it.
    let shown = crate::session_chat_send::capture_session_terminal_text_vt(&target.zmx_name).await;
    let shown = shown.ok_or_else(|| error(NOT_NOW, WAITS_FOR_CHAT))?;
    if holds_a_draft(agent, &shown) {
        return Err(error(NOT_NOW, WAITS_FOR_DRAFT));
    }
    Ok(())
}

/// What a send answers that typed the text but didn't press Return.
pub(crate) fn left_in_box() -> DomainStateError {
    error(OVER, LEFT_IN_BOX)
}

fn holds_a_draft(agent: Option<&str>, screen: &str) -> bool {
    let input = agent
        .and_then(|agent| crate::session_chat_composer::session_chat_composer_input(agent, screen));
    input.is_some_and(|input| !input.is_empty())
}

fn screen_takes(
    screen: &SessionChatTerminalDetection,
    agent: Option<&str>,
    allowed: bool,
    asks: bool,
) -> Result<(), DomainStateError> {
    if screen.prompt.is_some() || screen.composer.waits_on_question() {
        return Err(error(NOT_NOW, WAITS_FOR_PROMPT));
    }
    if !screen.captured || screen.composer.blocks_message_for(agent) {
        return Err(error(NOT_NOW, WAITS_FOR_CHAT));
    }
    let options = screen.options.as_ref();
    let mode = options.and_then(|options| options.selection.mode.as_ref());
    let mode_asks = mode.is_some_and(|mode| {
        mode.source == SessionChatOptionEvidence::Terminal
            && matches!(
                mode.value.as_str(),
                "manual" | "plan" | "accept-edits" | "auto"
            )
    });
    if allowed || (asks && mode_asks) {
        Ok(())
    } else {
        Err(error(NEEDS_YES, WAITS_FOR_YES))
    }
}

/// How old the other computer's word on one of its apps may be when a message is looked at, and
/// right before it goes in.
const WORD_WITHIN_MS: i64 = 15_000;
const LAST_WORD_WITHIN_MS: i64 = 3_000;

/// The chat as gxserver knows it, once the app may still send there.
struct Look {
    asleep: bool,
    working: bool,
    prompt_open: bool,
    /// A coordinator hands what it is told on to other chats, whatever its own mode is.
    coordinates: bool,
    /// Autopilot answers its approval cards, so it asks nobody.
    on_autopilot: bool,
    title: String,
}

/// Blocking.
fn look(state: &AppState, message: &Message, word_within_ms: i64) -> Result<Look, NotNow> {
    ask_again(state, &message.app_id, word_within_ms)?;
    look_here(state, message).map_err(NotNow::Over)
}

fn look_here(state: &AppState, message: &Message) -> Result<Look, String> {
    if state.outside_apps.runtime.messages.is_after_a_no(message) {
        return Err(AFTER_A_NO.into());
    }
    let app = still_in(&state.outside_apps.runtime, &message.app_id, Level::Send)?;
    let reach = Reach::of(state, &app)?;
    let row = reach.chat(&format!("{}:{}", message.project_id, message.session_id))?;
    let lifecycle = crate::presentation::effective_lifecycle_state(&row);
    if lifecycle == "stopped" {
        return Err("This chat is closed. The user can open it again in Ghostex.".into());
    }
    let now = chrono::Utc::now().to_rfc3339();
    let coordinator =
        crate::coordinators::read_coordinator(&reach.db, &message.project_id, &message.session_id);
    let main = reach
        .project(&message.project_id)
        .and_then(crate::autopilot::main_project_of);
    let on_autopilot = crate::autopilot::may_answer_approvals(
        &message.project_id,
        main.as_deref(),
        &message.session_id,
    );
    Ok(Look {
        on_autopilot,
        asleep: lifecycle != "running",
        working: crate::presentation::presentation_activity(&row, &now) == "working",
        prompt_open: crate::session_approval::session_awaits_answer(&row)
            || crate::session_approval::session_awaits_approval(&row, &now),
        coordinates: !matches!(coordinator, Ok(None)),
        title: row["title"].as_str().unwrap_or_default().to_string(),
    })
}

/// One look at a message that waits: hands it over when the chat takes it. Whether it is over.
async fn attempt(state: &Arc<AppState>, id: &str) -> bool {
    let messages = &state.outside_apps.runtime.messages;
    let Some(message) = messages.get(id) else {
        return true;
    };
    if !matches!(message.stands, Stands::Waiting(_)) {
        return true;
    }
    let end = |why: String| {
        messages.while_it_waits(id, Stands::Ended(why));
        true
    };
    let wait = |why: &'static str| !messages.while_it_waits(id, Stands::Waiting(why));
    let (known, one) = (state.clone(), message.clone());
    let looked = move || look(&known, &one, WORD_WITHIN_MS);
    let looked = tokio::task::spawn_blocking(looked).await;
    let chat = match looked {
        Ok(Ok(chat)) => chat,
        Ok(Err(NotNow::Over(why))) => return end(why),
        Ok(Err(NotNow::Unasked)) if now_ms() < message.until_ms => return wait(WAITS_FOR_COMPUTER),
        Ok(Err(NotNow::Unasked)) => {
            return end("The computer this app is connected to couldn't be reached.".into())
        }
        Err(_) => return wait(WAITS_FOR_CHAT),
    };
    if now_ms() >= message.until_ms {
        return end("Nobody answered and the chat wasn't free for 10 minutes.".into());
    }
    if chat.prompt_open {
        return wait(WAITS_FOR_PROMPT);
    }
    if (chat.coordinates || chat.on_autopilot) && !message.allowed {
        return ask(state, id, &message, &chat.title);
    }
    if chat.asleep {
        let woken = crate::session_chat_send_wake::wake_sleeping_session(
            state,
            &message.project_id,
            &message.session_id,
        );
        return match woken.await {
            WakeOutcome::Blocked(why) => end(format!("The chat can't be opened: {why}.")),
            _ => wait(WAITS_FOR_CHAT),
        };
    }
    if chat.working {
        return wait(WAITS_FOR_CHAT);
    }
    let Ok(known) = uuid::Uuid::parse_str(id) else {
        return true;
    };
    let source = SessionChatMessageSource::OutsideApp(known);
    messages.set(id, |message| message.sent_ms = now_ms());
    let sent = send_session_chat_message_internal(
        state,
        &message.project_id,
        &message.session_id,
        &message.text,
        &[],
        source,
    );
    match sent.await {
        Ok(_) => {
            // Also after a no that came while it went in: it is in the chat.
            messages.set(id, |message| message.stands = Stands::Sent);
            note_sent(&message, &chat.title);
            true
        }
        Err(error) if error.code == NEEDS_YES => ask(state, id, &message, &chat.title),
        Err(error) if error.code == OVER => end(error.message),
        Err(error) if error.code == crate::session_chat_send::SESSION_CHAT_PROMPT_WAITING_CODE => {
            wait(WAITS_FOR_PROMPT)
        }
        Err(error) if NOTHING_SENT.contains(&error.code) => wait(match error.message.as_str() {
            WAITS_FOR_PROMPT => WAITS_FOR_PROMPT,
            WAITS_FOR_DRAFT => WAITS_FOR_DRAFT,
            WAITS_FOR_COMPUTER => WAITS_FOR_COMPUTER,
            _ => WAITS_FOR_CHAT,
        }),
        // It may have arrived, or the user stopped it, so it isn't sent a second time.
        Err(_) => end(NOT_CONFIRMED.into()),
    }
}

fn note_sent(message: &Message, title: &str) {
    use crate::audit::{record, Action, Actor, Outcome};
    let summary = format!("The app \"{}\" wrote in \"{title}\"", message.app_name);
    let action = Action::new("outsideApps.sent", summary);
    let target = format!("{}:{}", message.project_id, message.session_id);
    record(action.target(target), Actor::Ghostex, Outcome::Done, None);
}

/// Asks the user once, in the Inbox of the chat and on their phone. Whether it is over.
fn ask(state: &AppState, id: &str, message: &Message, title: &str) -> bool {
    let messages = &state.outside_apps.runtime.messages;
    if message.words.chars().count() > TO_ALLOW_MAX {
        let long = format!("The user has to allow each message to this chat, and this one is too long for that. Keep it under {TO_ALLOW_MAX} characters.");
        messages.while_it_waits(id, Stands::Ended(long));
        return true;
    }
    if messages.is_after_a_no(message) {
        messages.while_it_waits(id, Stands::Ended(AFTER_A_NO.into()));
        return true;
    }
    if message.card.is_none() {
        let summary = format!("Let the app \"{}\" write in \"{title}\"?", message.app_name);
        let detail = format!(
            "What this chat does then may happen without asking you. The app wrote:\n\n{}",
            as_quote(&message.words)
        );
        let left = (message.until_ms - now_ms()).max(1_000) as u64;
        let mut action = ActionRequest::new(SensitiveAction::OutsideAppMessage, summary)
            .detail(detail)
            .target(format!("{}:{}", message.project_id, message.session_id))
            .params(json!({ "message": id }))
            // Every message is a question of its own, also two for the same chat.
            .replaces(id)
            .pending_ttl(left)
            .resume(RESUME, json!({ "message": id }));
        action.approve_label = Some("Send it".to_string());
        // The chat it is about, so that it stands in that chat's Inbox.
        let chat = Principal::Session {
            project_id: message.project_id.clone(),
            session_id: message.session_id.clone(),
            role: SessionRole::Agent,
        };
        let by = crate::security::requester_for(&chat, &message.app_name);
        let now = crate::security::now_ms();
        let card = state.security.open_request(&chat, by, &action, now).request;
        messages.set(id, |message| message.card = Some(card.id));
    }
    !messages.while_it_waits(id, Stands::Waiting(WAITS_FOR_YES))
}

/// Every line behind a mark, so that no words of an app read like Ghostex's own.
fn as_quote(words: &str) -> String {
    let lines: Vec<String> = words.lines().map(|line| format!("> {line}")).collect();
    lines.join("\n")
}

fn message_of(state: &AppState, request: &ApprovalRequest) -> Option<String> {
    let kept = state.security.approvals.resume_of(&request.id, RESUME)?;
    kept["message"].as_str().map(str::to_string)
}

/// The user pressed "Send it": this message, in this chat, once.
pub(crate) fn approved(state: &AppState, request: &ApprovalRequest) -> Result<(), String> {
    let id = message_of(state, request);
    state.security.approvals.spend_approved(&request.id);
    let id = id.ok_or("This request no longer says what it asked for.")?;
    let runtime = &state.outside_apps.runtime;
    runtime.messages.set(&id, |message| message.allowed = true);
    Ok(())
}

pub(crate) fn denied(state: &AppState, request: &ApprovalRequest) {
    let messages = &state.outside_apps.runtime.messages;
    // Not by `message_of`: a denied request no longer says what it was to go on with.
    if let Some((id, message)) = messages.of_card(&request.id) {
        messages.note_no(&message.app_id, chat_of(&message));
        messages.while_it_waits(&id, Stands::Ended("The user said no.".into()));
    }
}

/// Whether nothing waits for the answer any more: the app was switched off, or gxserver started
/// again and holds no messages.
pub(crate) fn is_moot(state: &AppState, request: &ApprovalRequest) -> bool {
    let message = message_of(state, request);
    let message = message.and_then(|id| state.outside_apps.runtime.messages.get(&id));
    !message.is_some_and(|message| matches!(message.stands, Stands::Waiting(_)))
}

/// Looks after a message until it is over. In a task of its own from the start: the app's call may
/// end at any moment, and a send cut off in the middle leaves half a text in the chat.
async fn see_through(state: Arc<AppState>, id: String) {
    let mut every = crate::ticks::steady_interval(LOOK_EVERY);
    loop {
        every.tick().await;
        if attempt(&state, &id).await {
            break;
        }
    }
    let message = state.outside_apps.runtime.messages.get(&id);
    if let Some(card) = message.and_then(|message| message.card) {
        let now = crate::security::now_ms();
        (state.security).withdraw(&card, "the app's message is over", now);
    }
}

fn say(id: &str, stands: &Stands) -> Value {
    match stands {
        Stands::Sent => json!({ "message": id, "state": "sent" }),
        Stands::Waiting(why) => json!({ "message": id, "state": "waiting", "why": why }),
        Stands::Ended(why) => json!({ "message": id, "state": "not sent", "why": why }),
    }
}

/// Takes an app's words for a chat it reaches, and answers how they stand a moment later. `first`:
/// the first message of a chat the app just started, whose agent takes longer to come up than a
/// call should.
pub(super) async fn hand_over(
    state: &Arc<AppState>,
    app: &OutsideApp,
    chat: (String, String),
    text: String,
    words: String,
    first: bool,
) -> Result<Value, String> {
    let (id, now) = (uuid::Uuid::new_v4().to_string(), now_ms());
    let message = Message {
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        project_id: chat.0,
        session_id: chat.1,
        text,
        words,
        until_ms: now + WAITS_MS,
        stands: Stands::Waiting(WAITS_FOR_CHAT),
        sent_ms: 0,
        card: None,
        allowed: false,
    };
    let messages = &state.outside_apps.runtime.messages;
    if messages.was_refused(&message.app_id, &chat_of(&message)) {
        return Err(AFTER_A_NO.into());
    }
    if !messages.take_in(&id, message, now) {
        return Err(format!(
            "{WAITING_MAX} of your messages wait already. Look at them with check_message first."
        ));
    }
    tokio::spawn(see_through(state.clone(), id.clone()));
    let began = std::time::Instant::now();
    while !first && began.elapsed() < WATCHES {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let settled = messages.get(&id).is_none_or(|message| {
            message.card.is_some() || !matches!(message.stands, Stands::Waiting(_))
        });
        if settled {
            break;
        }
    }
    let stands = messages.get(&id).map(|message| message.stands);
    stands.map_or_else(|| Err("Try again.".into()), |stands| Ok(say(&id, &stands)))
}

/// A message of an app as `wait_for_chat` sees it.
pub(super) struct Heard {
    /// `project:chat`.
    pub(super) chat: String,
    /// What `check_message` says of it.
    pub(super) said: Value,
    /// When it began to go in, once it is in the chat.
    pub(super) sent_ms: Option<i64>,
    pub(super) waits: bool,
}

/// The message `id` of this app, or its newest one for `chat`.
pub(super) fn heard(
    messages: &Messages,
    app_id: &str,
    id: Option<&str>,
    chat: &str,
) -> Option<Heard> {
    let all = messages.lock();
    let mut own = all.iter().filter(|(_, message)| message.app_id == app_id);
    let place = |message: &Message| format!("{}:{}", message.project_id, message.session_id);
    let (id, message) = match id {
        Some(id) => own.find(|(own, _)| own.as_str() == id)?,
        None => own
            .filter(|(_, message)| place(message) == chat)
            .max_by_key(|(_, message)| message.until_ms)?,
    };
    Some(Heard {
        chat: place(message),
        said: say(id, &message.stands),
        sent_ms: (message.stands == Stands::Sent).then_some(message.sent_ms),
        waits: matches!(message.stands, Stands::Waiting(_)),
    })
}

/// How a message of this app stands.
pub(super) fn check(state: &AppState, app: &OutsideApp, id: &str) -> Result<Value, String> {
    let message = state.outside_apps.runtime.messages.get(id);
    let own = message.filter(|message| message.app_id == app.id);
    own.map(|message| say(id, &message.stands))
        .ok_or_else(|| NO_MESSAGE.into())
}

/// The messages that wait, for the owner's own view.
pub(super) fn waiting(messages: &Messages) -> Vec<Value> {
    let all = messages.lock();
    let waits = all.values().filter_map(|message| match message.stands {
        Stands::Waiting(why) => Some(json!({
            "appId": message.app_id,
            "projectId": message.project_id,
            "sessionId": message.session_id,
            "text": message.words,
            "why": why,
        })),
        _ => None,
    });
    waits.collect()
}

#[cfg(test)]
#[path = "send_tests.rs"]
mod tests;
