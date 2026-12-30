//! "In all chats": the app turned this computer to Skip permissions, after the system's own prompt;
//! here the running chats that follow the computer follow it now, not only when they start again.
//!
//! Only chats whose level nothing else names (`LevelSource::Computer`) and that are not in Plan.
//! They go on following: no level is saved as their own pick, so a computer that is lowered later
//! takes them along. Each is looked at again under its own lock right before its raise, so a pick
//! made meanwhile wins. A chat that is busy, reconnecting or in a Grok reply is tried again.

use std::time::Duration;

use serde_json::{Map, Value};

use super::after_reply::{begin, end, still_waits, Look, GIVE_UP_AFTER, LOOK_EVERY};
use super::endpoint::{log_raise, raise, read_session, Raised};
use super::why::{asks_at_every_level, follows_computer};
use crate::acp::approval::{stored_session_approval_level, AcpApprovalLevel};
use crate::audit::Actor;
use crate::server::AppState;

/// How long a press waits to say how many chats changed; the others go on after it.
const TELL_WITHIN: Duration = Duration::from_secs(8);

type Chat = (String, String);

/// This computer's settings, as the app's Settings saved them. BLOCKING.
fn settings(state: &AppState) -> Map<String, Value> {
    crate::shared_settings_file::read_shared_settings(&state.paths)
        .and_then(|settings| settings.as_object().cloned())
        .unwrap_or_default()
}

/// Whether this computer counts as Skip permissions now, which nothing here changes. BLOCKING.
pub(super) fn computer_skips(state: &AppState) -> bool {
    use ghostex_settings_catalog::permission_level::{computer_level, PermissionLevel};
    computer_level(&settings(state)) == PermissionLevel::SkipPermissions
}

/// Whether nothing but the computer names this chat's level. BLOCKING.
pub(super) fn follows(state: &AppState, session: &Value) -> bool {
    let project = session
        .get("projectId")
        .and_then(Value::as_str)
        .and_then(|id| {
            let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
            crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
                .get_project(id)
                .ok()
                .flatten()
        });
    follows_computer(session, project.as_ref(), &settings(state))
}

/// What to do with a chat now. `host` is its running host's own answer.
pub(super) fn look(family: &str, host: Option<&Value>, keeps_waiting: bool) -> Look {
    let Some(host) = host else {
        return Look::Wait;
    };
    if crate::acp::is_plan(host.get("nativeMode").and_then(Value::as_str))
        // An older OpenCode host lets its waiting requests through on a raise.
        || (family == "opencode" && !keeps_waiting)
    {
        return Look::Drop;
    }
    let working = host.get("working").and_then(Value::as_bool) != Some(false);
    if family == "grok" && working {
        return Look::Wait;
    }
    Look::Raise
}

/// Whether the computer skips still and this chat follows it still, read anew: whatever the user
/// lowered or picked meanwhile wins.
pub(super) async fn follows_skipping(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    tokio::task::spawn_blocking(move || {
        computer_skips(&state)
            && read_session(&state, &project_id, &session_id)
                .is_some_and(|session| follows(&state, &session))
    })
    .await
    .unwrap_or(false)
}

/// BLOCKING. [`look`] with everything read anew.
fn look_now(state: &AppState, (project_id, session_id): &Chat) -> Look {
    let Some(session) = read_session(state, project_id, session_id) else {
        return Look::Drop;
    };
    let Some(family) = crate::acp::session_acp_family(&session) else {
        return Look::Drop;
    };
    let level = stored_session_approval_level(&session).unwrap_or_default();
    if level == AcpApprovalLevel::FullAccess
        || asks_at_every_level(&session)
        || !computer_skips(state)
        || !follows(state, &session)
    {
        return Look::Drop;
    }
    let host = crate::acp::channel::channel_state_fresh(project_id, session_id);
    let keeps_waiting =
        crate::acp::channel::live(project_id, session_id, crate::acp::KEEPS_WAITING).is_some();
    look(&family, host.as_ref(), keeps_waiting)
}

async fn look_at(state: &AppState, chat: &Chat) -> Look {
    let (state, chat) = (state.clone(), chat.clone());
    tokio::task::spawn_blocking(move || look_now(&state, &chat))
        .await
        .unwrap_or(Look::Wait)
}

/// How one chat took it, for the press's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Took {
    Now,
    Later,
    Failed,
    /// It keeps its own level, is in Plan, or skips already.
    Kept,
}

type Tell = tokio::sync::mpsc::UnboundedSender<Took>;

/// Raises one chat, again and again while it can't take the level yet.
async fn bring_along(state: AppState, chat: Chat, tell: Tell) {
    // One word per chat, its first: the press counts them.
    let mut tell = Some(tell);
    let mut say = move |took: Took| {
        if let Some(tell) = tell.take() {
            let _ = tell.send(took);
        }
    };
    let (project_id, session_id) = (chat.0.as_str(), chat.1.as_str());
    // Look before taking a wait slot: a chat that keeps its own level, is in Plan, or skips
    // already never counts as "will as soon as possible" and never touches another wait.
    let first = look_at(&state, &chat).await;
    if first == Look::Drop {
        say(Took::Kept);
        return;
    }
    // Another card's press waits for this very chat already.
    let Some(number) = begin(project_id, session_id, true) else {
        say(Took::Later);
        return;
    };
    let mut next = Some(first);
    let started = std::time::Instant::now();
    while started.elapsed() < GIVE_UP_AFTER && still_waits(project_id, session_id, number) {
        let mut took = Took::Later;
        let seen = match next.take() {
            Some(seen) => seen,
            None => look_at(&state, &chat).await,
        };
        match seen {
            Look::Wait => {}
            Look::Drop => took = Took::Kept,
            Look::Raise => {
                let raised = raise(&state, project_id, session_id, true, || async {
                    still_waits(project_id, session_id, number)
                        && look_at(&state, &chat).await == Look::Raise
                })
                .await;
                let log = |why: Option<&str>| {
                    log_raise(&Actor::Ghostex, project_id, session_id, why);
                };
                match raised {
                    Raised::Now => {
                        log(None);
                        took = Took::Now;
                    }
                    Raised::Saved => {
                        log(None);
                        say(Took::Later);
                        break;
                    }
                    // Looked at again: it may be in Plan, or wait for its reply.
                    Raised::NotWanted => {}
                    Raised::Failed(why) if why.contains(crate::acp::GROK_WAIT_FOR_TURN) => {}
                    Raised::Failed(why) => {
                        log(Some(&why));
                        took = Took::Failed;
                    }
                }
            }
        }
        say(took);
        if took != Took::Later {
            break;
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
    // Ended before its first word: the user picked a level for it.
    say(Took::Kept);
    end(project_id, session_id, number);
}

/// Brings one chat along once more, with nobody waiting for word of it.
pub(super) fn again(state: &AppState, chat: Chat) {
    let (tell, _) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(bring_along(state.clone(), chat, tell));
}

/// The running chats other than `pressed` on their way to Skip permissions.
pub(super) struct Others {
    told: tokio::sync::mpsc::UnboundedReceiver<Took>,
    tell: Tell,
    count: usize,
}

/// How many running chats stopped asking, will soon, or could not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Reached {
    pub(super) now: usize,
    pub(super) later: usize,
    pub(super) failed: usize,
}

/// Starts bringing the running chats along. The caller has checked that the user's own device
/// pressed and that the computer skips already.
pub(super) async fn start(state: &AppState, pressed: &Chat) -> std::io::Result<Others> {
    let chats: Vec<Chat> = crate::pi_chat_channel::live_native_chats()
        .into_iter()
        .filter(|chat| chat != pressed)
        .collect();
    // Chats on Skip permissions already: the computer's "never stop" is new for their cards too,
    // also for one whose host isn't connected now and stores its card again when it is.
    let marked = {
        let (state, chats) = (state.clone(), chats.clone());
        tokio::task::spawn_blocking(move || {
            let sessions = crate::storage::open_gxserver_database(&state.paths)
                .map_err(std::io::Error::other)
                .and_then(|db| {
                    crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
                        .list_sessions_excluding_stopped(None)
                        .map_err(|error| std::io::Error::other(error.message))
                })?;
            let skipping: Vec<Chat> = sessions
                .iter()
                .filter(|session| {
                    crate::acp::session_is_acp(session)
                        && stored_session_approval_level(session)
                            == Some(AcpApprovalLevel::FullAccess)
                })
                .filter_map(|session| {
                    let id = |key: &str| Some(session.get(key)?.as_str()?.to_string());
                    let chat = (id("projectId")?, id("sessionId")?);
                    (chats.contains(&chat)
                        || crate::agents::session_chat_prompt_setting(session).is_some())
                    .then_some(chat)
                })
                .collect();
            super::left_waiting::mark(&state.paths, &skipping).map(|()| skipping)
        })
        .await
        .map_err(std::io::Error::other)??
    };
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        for (project_id, session_id) in marked {
            super::left_waiting::settle(&paths, &project_id, &session_id);
        }
    });
    let (tell, told) = tokio::sync::mpsc::unbounded_channel();
    let mut others = Others {
        told,
        tell,
        count: 0,
    };
    for chat in chats {
        others.also(state, chat);
    }
    Ok(others)
}

impl Others {
    /// One more: the pressed chat, when its own request could not be allowed.
    pub(super) fn also(&mut self, state: &AppState, chat: Chat) {
        self.count += 1;
        tokio::spawn(bring_along(state.clone(), chat, self.tell.clone()));
    }

    /// How it went so far; a chat that said nothing yet counts as later.
    pub(super) async fn reached(mut self) -> Reached {
        let mut reached = Reached::default();
        let until = tokio::time::Instant::now() + TELL_WITHIN;
        let mut open = self.count;
        while open > 0 {
            let Ok(Some(took)) = tokio::time::timeout_at(until, self.told.recv()).await else {
                break;
            };
            open -= 1;
            match took {
                Took::Now => reached.now += 1,
                Took::Later => reached.later += 1,
                Took::Failed => reached.failed += 1,
                Took::Kept => {}
            }
        }
        reached.later += open;
        reached
    }
}

/// What the app says after the press.
pub(super) fn words(reached: Reached) -> String {
    let chats = |count: usize| match count {
        1 => "1 other running chat".to_string(),
        _ => format!("{count} other running chats"),
    };
    let mut text = "Skip permissions is on for this computer.".to_string();
    if reached.now > 0 {
        text += &format!(" {} stopped asking.", chats(reached.now));
    }
    if reached.later > 0 {
        text += &format!(" {} will as soon as possible.", chats(reached.later));
    }
    if reached.failed > 0 {
        text += &format!(" {} could not be changed.", chats(reached.failed));
    }
    text
}
