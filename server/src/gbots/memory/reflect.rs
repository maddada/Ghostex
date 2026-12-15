//! Memory reflection: after a GBot's chat finishes a piece of work and stays quiet for a while,
//! gxserver asks the Quick tasks model (Settings > Agents) to read what was said since the last
//! reflection next to the bot's `MEMORY.md`, and adds the 0 to 3 notes worth keeping
//! (preferences, decisions, open loops). Each note is an ordinary memory write by `auto`: budget,
//! secret redaction and the journal with Undo apply, and the Memory tab marks it "(auto)".
//! Nothing is typed into the chat. The bot's "Keeps memory on its own" switch (`memoryEnabled`)
//! turns it off together with recall (recall.rs).
//!
//! CDXC:GBots 2026-12-11 DECISION:
//! User (Q1254 "Build it: background pass", from the Live page "GBots vs coordinator threads" idea "Auto memory reflection & recall"): GBots reflect after work and save what they learned on their own, with one short background model call per finished piece of work and nothing shown in the chat; every note journaled with Undo and marked auto; at most once per finished task and never while the conversation is still going; a per-bot switch turns it off. Supersedes the 2026-11-09 Q-C A rule "no background pass that notices facts" (memory/mod.rs).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::{json, Map, Value};

use crate::gbots::folder::{bot_folder, write_atomic, MEMORY_DIR, MEMORY_FILE};
use crate::gbots::record::{read_bot, Bot};
use crate::server::AppState;
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE;

/// How long a chat stays idle after a turn before it is reflected on: a reply within this time
/// means the conversation goes on, and the reflection waits for its end.
const QUIET_FOR: Duration = Duration::from_secs(3 * 60);
/// Transcript messages read back, and how much of them goes into the prompt.
const MESSAGES_READ: usize = 80;
const MESSAGE_MAX_CHARS: usize = 1_500;
const TRANSCRIPT_MAX_CHARS: usize = 16_000;
/// Less than this much new conversation is not worth a model call.
const MIN_NEW_CHARS: usize = 200;
pub(crate) const NOTES_MAX: usize = 3;
const NOTE_MAX_CHARS: usize = 300;
/// Where the newest reflected message of each chat is kept, inside the bot's memory folder (not a
/// topic: topics are `.md`).
const REFLECTED_FILE: &str = "reflected.json";
/// The journal's `by` for a note this pass saved.
pub(crate) const AUTO_BY: &str = "auto";

/// Each chat's turn-end count: a newer turn end (or the chat working again) makes an older wait
/// stale.
static WAITS: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Bots being reflected on now, so two chats of one bot never run the pass at once.
static RUNNING: LazyLock<Mutex<std::collections::HashSet<String>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

fn chat_key(session: &Value) -> String {
    format!(
        "{}:{}",
        session["projectId"].as_str().unwrap_or_default(),
        session["sessionId"].as_str().unwrap_or_default()
    )
}

fn bump(key: &str) -> u64 {
    let mut waits = WAITS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = waits.get(key).copied().unwrap_or_default() + 1;
    waits.insert(key.to_string(), next);
    next
}

fn still(key: &str, generation: u64) -> bool {
    WAITS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(key)
        .copied()
        == Some(generation)
}

/// Called on every agent activity change, next to the daily log (log.rs): a GBot chat that starts
/// working cancels its wait; one that finishes a turn waits [`QUIET_FOR`], then is reflected on.
pub(crate) fn observe_activity(
    state: &AppState,
    previous: &str,
    next: &str,
    activity: &Map<String, Value>,
    session: &Value,
) {
    let Some((bot_id, _)) = crate::gbots::session::chat_of(session) else {
        return;
    };
    let bot_id = bot_id.to_string();
    let key = chat_key(session);
    if next == "working" {
        bump(&key);
        return;
    }
    if previous != "working" {
        return;
    }
    let source = activity
        .get("attentionSource")
        .and_then(Value::as_str)
        .or_else(|| {
            session
                .pointer("/runtimeSettings/agentActivity/attentionSource")
                .and_then(Value::as_str)
        });
    if next == "attention" && source != Some(TURN_COMPLETE_ATTENTION_SOURCE) {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let generation = bump(&key);
    let state = state.clone();
    let session = session.clone();
    handle.spawn(async move {
        tokio::time::sleep(QUIET_FOR).await;
        if !still(&key, generation) {
            return;
        }
        {
            let mut running = RUNNING
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !running.insert(bot_id.clone()) {
                return;
            }
        }
        let outcome = reflect(&state, &bot_id, &key, &session).await;
        RUNNING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&bot_id);
        if let Err(error) = outcome {
            let _ = state.logger.log(crate::logging::GxserverLogInput {
                level: crate::logging::LogLevel::Warn,
                event: "gbotsMemoryReflectionFailed".to_string(),
                server_id: Some(state.metadata.server_id.clone()),
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(error),
                details: Some(json!({ "botId": bot_id, "chat": key })),
            });
        }
    });
}

fn reflected_path(folder: &Path) -> std::path::PathBuf {
    folder.join(MEMORY_DIR).join(REFLECTED_FILE)
}

fn reflected_until(folder: &Path, key: &str) -> Option<i64> {
    let text = std::fs::read_to_string(reflected_path(folder)).ok()?;
    serde_json::from_str::<Value>(&text)
        .ok()?
        .get(key)?
        .as_i64()
}

fn mark_reflected(folder: &Path, key: &str, until: i64) {
    let path = reflected_path(folder);
    let mut map = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
        .unwrap_or_default();
    map.insert(key.to_string(), json!(until));
    let _ = write_atomic(&path, &format!("{}\n", Value::Object(map)));
}

fn message_text(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn clipped(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The conversation since `after` as `User:` / `<bot>:` paragraphs (newest kept when long) and the
/// newest message's time; `None` when nobody wrote to the bot in it or it is too short to matter.
pub(crate) fn new_conversation(
    messages: &[SessionChatMessage],
    after: Option<i64>,
    bot_name: &str,
) -> Option<(String, i64)> {
    let mut parts = Vec::new();
    let mut newest = after.unwrap_or_default();
    let mut asked = false;
    for message in messages {
        if message.queued {
            continue;
        }
        let at = message.timestamp.unwrap_or_default();
        if after.is_some_and(|after| at <= after) {
            continue;
        }
        let who = match message.role {
            SessionChatRole::User => {
                asked = true;
                "User"
            }
            SessionChatRole::Assistant => bot_name,
            _ => continue,
        };
        let text = message_text(message);
        if text.is_empty() {
            continue;
        }
        newest = newest.max(at);
        parts.push(format!("{who}: {}", clipped(&text, MESSAGE_MAX_CHARS)));
    }
    if !asked {
        return None;
    }
    let mut kept = Vec::new();
    let mut used = 0;
    for part in parts.iter().rev() {
        if used + part.len() > TRANSCRIPT_MAX_CHARS {
            break;
        }
        used += part.len();
        kept.push(part.as_str());
    }
    kept.reverse();
    let text = kept.join("\n\n");
    (text.len() >= MIN_NEW_CHARS).then_some((text, newest))
}

pub(crate) fn prompt(bot: &Bot, memory: &str, topics: &[String], conversation: &str) -> String {
    let memory = if memory.trim().is_empty() {
        "(empty)"
    } else {
        memory.trim()
    };
    let topics = if topics.is_empty() {
        "(none)".to_string()
    } else {
        topics.join("\n")
    };
    format!(
        "You keep the long-term memory of {name}, an AI coworker. Read the conversation below and decide what {name} should remember in future chats.\n\n\
Keep only lasting things: how the user likes things done (preferences, names, tone), decisions the user made, facts about the user's work that will matter again, and open loops (something promised, waiting on someone, due later).\n\
Skip: anything already in the memory below (even in other words), one-off task details, what was simply done, guesses, and secrets (passwords, keys, tokens).\n\n\
Answer with at most {max} lines, one per note, each exactly `NOTE: <one plain sentence>`; for something that stops mattering on a date, `NOTE until YYYY-MM-DD: <sentence>`. If nothing is worth keeping, answer exactly `NONE`. No other text.\n\n\
Current memory (MEMORY.md):\n<<<\n{memory}\n>>>\n\n\
Topic notes it already has:\n{topics}\n\n\
Conversation:\n<<<\n{conversation}\n>>>",
        name = bot.name,
        max = NOTES_MAX,
    )
}

/// The notes in the model's answer: `(text, until)`, at most [`NOTES_MAX`].
pub(crate) fn parse_notes(answer: &str) -> Vec<(String, Option<NaiveDate>)> {
    let mut notes = Vec::new();
    for line in answer.lines() {
        let line = line
            .trim()
            .trim_start_matches(['-', '*', ' '])
            .trim_matches('`');
        let Some(rest) = line.strip_prefix("NOTE") else {
            continue;
        };
        let (until, text) = if let Some(rest) = rest.strip_prefix(" until ") {
            let Some((date, text)) = rest.split_once(':') else {
                continue;
            };
            (
                NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d").ok(),
                text,
            )
        } else if let Some(text) = rest.strip_prefix(':') {
            (None, text)
        } else {
            continue;
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        notes.push((clipped(text, NOTE_MAX_CHARS), until));
        if notes.len() == NOTES_MAX {
            break;
        }
    }
    notes
}

async fn reflect(state: &AppState, bot_id: &str, key: &str, session: &Value) -> Result<(), String> {
    let bot = {
        let db = crate::storage::open_gxserver_database(&state.paths)
            .map_err(|error| error.to_string())?;
        match read_bot(&db, bot_id).map_err(|error| error.message)? {
            Some(bot) => bot,
            None => return Ok(()),
        }
    };
    if !bot.memory_enabled || bot.paused_at.is_some() {
        return Ok(());
    }
    if crate::server::title_generation::quick_tasks_off_here(&state.paths)
        || !crate::server::title_generation::background_job_enabled_here(
            &state.paths,
            crate::server::title_generation::BACKGROUND_MODEL_GBOT_MEMORY_KEY,
        )
    {
        return Ok(());
    }
    let folder = bot_folder(&state.paths, &bot.bot_id);
    if !folder.exists() {
        return Ok(());
    }
    let session = session.clone();
    let messages = tokio::task::spawn_blocking(move || {
        crate::notification_feed::body::tail_messages_within(&session, MESSAGES_READ)
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default();
    let Some((conversation, newest)) =
        new_conversation(&messages, reflected_until(&folder, key), &bot.name)
    else {
        return Ok(());
    };
    let memory = super::store::read_file(&folder, MEMORY_FILE).unwrap_or_default();
    let topics = super::topics::index_lines(&folder);
    let answer = crate::extensions::script::quick::ask(
        state,
        &prompt(&bot, &memory, &topics, &conversation),
        "GBot memory",
    )
    .await?;
    // Read once, whatever came of it: the same conversation is never sent twice.
    mark_reflected(&folder, key, newest);
    let notes = parse_notes(&answer);
    if notes.is_empty() {
        return Ok(());
    }
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let db =
            crate::storage::open_gxserver_database(&paths).map_err(|error| error.to_string())?;
        for (text, until) in notes {
            let mut params = Map::new();
            params.insert("text".into(), json!(text));
            if let Some(until) = until.filter(|until| *until > chrono::Local::now().date_naive()) {
                params.insert("until".into(), json!(until.format("%Y-%m-%d").to_string()));
            }
            // A note the budget or the checks refuse is skipped; the others still go in.
            let _ = super::ops::add(&paths, &db, &bot, &folder, AUTO_BY, &params);
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}
