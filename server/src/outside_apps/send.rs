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
/// How long a call waits for a message to arrive before it answers "waiting".
const FIRST_LOOKS: u32 = 3;
/// The longest text the user is asked to allow: they have to read it whole.
const TO_ALLOW_MAX: usize = 4_000;

const RESUME: &str = "outsideAppMessage";
/// A chat that has to be asked for the user's yes first.
const NEEDS_YES: &str = "outsideAppNeedsYes";
/// A chat that doesn't take the text right now.
const NOT_NOW: &str = "outsideAppNotNow";

const WAITS_FOR_CHAT: &str = "It waits until the chat is free.";
const WAITS_FOR_PROMPT: &str = "The chat waits for an answer of the user. It goes in after that.";
const WAITS_FOR_YES: &str = "The user has to allow this message first: they were asked in Ghostex.";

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
}

impl Messages {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Message>> {
        self.all.lock().unwrap_or_else(|held| held.into_inner())
    }

    fn get(&self, id: &str) -> Option<Message> {
        self.lock().get(id).cloned()
    }

    fn set(&self, id: &str, change: impl FnOnce(&mut Message)) {
        if let Some(message) = self.lock().get_mut(id) {
            change(message);
        }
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

/// Whether a Native chat takes an app's text now. Its agent answers for itself.
pub(crate) async fn native_takes(
    target: &SessionChatSendTarget,
    allowed: bool,
) -> Result<(), DomainStateError> {
    let (project, session) = (target.project_id.clone(), target.session_id.clone());
    let look = move || crate::acp::channel::channel_state_fresh(&project, &session);
    let host = tokio::task::spawn_blocking(look).await.ok().flatten();
    let host = host.ok_or_else(|| error(NOT_NOW, WAITS_FOR_CHAT))?;
    native_state_takes(&host, allowed)
}

fn native_state_takes(host: &Value, allowed: bool) -> Result<(), DomainStateError> {
    if !host["pendingPermission"].is_null() {
        return Err(error(NOT_NOW, WAITS_FOR_PROMPT));
    }
    if host["working"] != json!(false) {
        return Err(error(NOT_NOW, WAITS_FOR_CHAT));
    }
    if !allowed && !level_asks(host["approvalLevel"].as_str()) {
        return Err(error(NEEDS_YES, WAITS_FOR_YES));
    }
    Ok(())
}

/// The same for a terminal, from the screen the text is about to be typed on. Only Claude Code
/// shows its mode there all the time; every other agent counts as unknown.
pub(crate) fn terminal_takes(
    screen: &SessionChatTerminalDetection,
    agent: Option<&str>,
    allowed: bool,
) -> Result<(), DomainStateError> {
    if screen.prompt.is_some() || screen.composer.waits_on_question() {
        return Err(error(NOT_NOW, WAITS_FOR_PROMPT));
    }
    if !screen.captured || screen.composer.blocks_message_for(agent) {
        return Err(error(NOT_NOW, WAITS_FOR_CHAT));
    }
    let options = screen.options.as_ref();
    let mode = options.and_then(|options| options.selection.mode.as_ref());
    let asks = mode.is_some_and(|mode| {
        mode.source == SessionChatOptionEvidence::Terminal
            && matches!(
                mode.value.as_str(),
                "manual" | "plan" | "accept-edits" | "auto"
            )
    });
    if allowed || asks {
        Ok(())
    } else {
        Err(error(NEEDS_YES, WAITS_FOR_YES))
    }
}

/// The chat as gxserver knows it, once the app may still send there.
struct Look {
    asleep: bool,
    working: bool,
    prompt_open: bool,
    /// A coordinator hands what it is told on to other chats, whatever its own mode is.
    coordinates: bool,
    title: String,
}

/// Blocking.
fn look(state: &AppState, message: &Message) -> Result<Look, String> {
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
    Ok(Look {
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
        messages.set(id, |message| message.stands = Stands::Ended(why));
        true
    };
    let wait = |why: &'static str| {
        messages.set(id, |message| message.stands = Stands::Waiting(why));
        false
    };
    let (known, one) = (state.clone(), message.clone());
    let looked = tokio::task::spawn_blocking(move || look(&known, &one)).await;
    let chat = match looked {
        Ok(Ok(chat)) => chat,
        Ok(Err(why)) => return end(why),
        Err(_) => return wait(WAITS_FOR_CHAT),
    };
    if now_ms() >= message.until_ms {
        return end("Nobody answered and the chat wasn't free for 10 minutes.".into());
    }
    if chat.prompt_open {
        return wait(WAITS_FOR_PROMPT);
    }
    if chat.coordinates && !message.allowed {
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
    let source = SessionChatMessageSource::OutsideApp {
        allowed: message.allowed,
    };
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
            messages.set(id, |message| message.stands = Stands::Sent);
            note_sent(&message, &chat.title);
            true
        }
        Err(error) if error.code == NEEDS_YES => ask(state, id, &message, &chat.title),
        // It may have arrived, so it isn't sent a second time.
        Err(error) if error.code == "deliveryUnconfirmed" => {
            end("The chat didn't confirm it. Read the chat before you send it again.".into())
        }
        Err(error) if error.code == crate::session_chat_send::SESSION_CHAT_PROMPT_WAITING_CODE => {
            wait(WAITS_FOR_PROMPT)
        }
        Err(_) => wait(WAITS_FOR_CHAT),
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
        messages.set(id, |message| message.stands = Stands::Ended(long));
        return true;
    }
    if message.card.is_none() {
        let summary = format!("Let the app \"{}\" write in \"{title}\"?", message.app_name);
        let detail = format!(
            "What this chat does then may happen without asking you. The message:\n\n{}",
            message.words
        );
        let left = (message.until_ms - now_ms()).max(1_000) as u64;
        let mut action = ActionRequest::new(SensitiveAction::OutsideAppMessage, summary)
            .detail(detail)
            .target(format!("{}:{}", message.project_id, message.session_id))
            .params(json!({ "message": id }))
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
    messages.set(id, |message| {
        message.stands = Stands::Waiting(WAITS_FOR_YES)
    });
    false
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
    if let Some(id) = message_of(state, request) {
        let no = Stands::Ended("The user said no.".into());
        let runtime = &state.outside_apps.runtime;
        runtime.messages.set(&id, |message| message.stands = no);
    }
}

/// Whether nothing waits for the answer any more: the app was switched off, or gxserver started
/// again and holds no messages.
pub(crate) fn is_moot(state: &AppState, request: &ApprovalRequest) -> bool {
    let message = message_of(state, request);
    let message = message.and_then(|id| state.outside_apps.runtime.messages.get(&id));
    !message.is_some_and(|message| matches!(message.stands, Stands::Waiting(_)))
}

/// Looks after a message until it is over.
async fn see_through(state: Arc<AppState>, id: String) {
    let mut every = crate::ticks::steady_interval(LOOK_EVERY);
    every.tick().await;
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
/// the first message of a chat the app just started, whose agent takes a while to come up.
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
        card: None,
        allowed: false,
    };
    let messages = &state.outside_apps.runtime.messages;
    if !messages.take_in(&id, message, now) {
        return Err(format!(
            "{WAITING_MAX} of your messages wait already. Look at them with check_message first."
        ));
    }
    let mut over = false;
    for _ in 0..if first { 0 } else { FIRST_LOOKS } {
        over = attempt(state, &id).await;
        let asked = messages
            .get(&id)
            .is_none_or(|message| message.card.is_some());
        if over || asked {
            break;
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
    if !over {
        tokio::spawn(see_through(state.clone(), id.clone()));
    }
    let stands = messages.get(&id).map(|message| message.stands);
    stands.map_or_else(|| Err("Try again.".into()), |stands| Ok(say(&id, &stands)))
}

/// How a message of this app stands.
pub(super) fn check(state: &AppState, app: &OutsideApp, id: &str) -> Result<Value, String> {
    let message = state.outside_apps.runtime.messages.get(id);
    let own = message.filter(|message| message.app_id == app.id);
    own.map(|message| say(id, &message.stands))
        .ok_or_else(|| "No such message. Messages are remembered for a few minutes.".into())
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
