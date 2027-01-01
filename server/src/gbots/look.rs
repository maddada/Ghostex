//! A GBot's place in the GBots space: its face (a ghost with an expression, an emoji, or a small
//! picture), whether it is pinned or paused, its main chat, the last thing it said, its next
//! routine run, and the hello a new GBot sends. `/api/gbots` ops `setFace`, `pin`, `leaveActive`,
//! `pause`, `openMain`, `clearMain`.
//!
//! CDXC:GBots 2026-12-10 DECISION:
//! User (Live page "Gbots: their own space and a personal look", Q1210-Q1214): GBots get their own space on the rail, friendly rows ("show next run in tooltip and other details like that"), faces that are a ghost in the bot's colour (the default), an emoji or "a picture you add", and "1 main conversation basically which can be cleared if i want but i still want other sub sessions with him", each bot keeping its own memory and schedule; "when i start a new bot it should send me a message". So every chat may carry `runtimeSettings.gbot.main`, at most one open chat per bot has it, `openMain` opens or makes it and `clearMain` closes it and starts a fresh one; New GBot asks the new bot to say hello in its main chat.
//! SEE-ALSO: packages/gx-protocol/src/presentation.rs (`face`, `picture`, `pinned`, `nextRun` on `PresentationGbotsBot`; `main`, `lastMessage` on `PresentationGbotsChat`), packages/gx-core/src/sidebar_view/gbots.rs (the space's order), apps/desktop/src/app/native_sidebar/gbots_rows.rs (the rows), apps/mobile/app/src/contract/gbots.ts.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::SystemTime;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::record::{read_bot, require_bot, Bot};
use crate::coordinators::{now_iso, read_metadata, write_metadata};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

/// The ghost's expressions, in the order the face picker shows them.
pub(crate) const GHOST_FACES: [&str; 5] = ["eyes", "happy", "wink", "specs", "cheek"];
/// The largest picture kept (a data URL); clients send a small square already.
const PICTURE_MAX_CHARS: usize = 48_000;
/// How much of the last reply a row shows.
const LAST_MESSAGE_MAX_CHARS: usize = 200;

/// The first message a new GBot's main chat gets, so it says hello on its own.
const GREETING_TASK: &str = "You were just created. Say hello to the user in one or two short, friendly sentences in your own voice: who you are and what you can help with. Ask nothing else and do no work yet.";

fn sql(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite GBots error: {error}"),
    }
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// A bot's stored face, picture and pin.
#[derive(Default)]
struct Look {
    face: Option<String>,
    picture: Option<String>,
    pinned_at: Option<String>,
}

fn read_look(db: &Connection, bot_id: &str) -> Look {
    db.query_row(
        "SELECT face, picture, pinnedAt FROM gbots_bots WHERE botId = ?1",
        [bot_id],
        |row| {
            Ok(Look {
                face: row.get(0)?,
                picture: row.get(1)?,
                pinned_at: row.get(2)?,
            })
        },
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// The face and picture `show` reports, for GBot Settings' Face row: the stored face, else the
/// ghost it wears by default.
pub(crate) fn shown_look(db: &Connection, bot_id: &str) -> Value {
    let look = read_look(db, bot_id);
    json!({
        "face": look.face.unwrap_or_else(|| default_face(bot_id)),
        "picture": look.picture,
    })
}

/// The ghost a bot without a picked face wears: one of the expressions, from its id.
fn default_face(bot_id: &str) -> String {
    let sum: u32 = bot_id.bytes().map(u32::from).sum();
    format!("ghost:{}", GHOST_FACES[sum as usize % GHOST_FACES.len()])
}

/// `face` as stored, checked: `ghost:<expression>`, `emoji:<one emoji>` or `picture`.
fn checked_face(face: &str) -> Result<String, DomainStateError> {
    if let Some(expression) = face.strip_prefix("ghost:") {
        if GHOST_FACES.contains(&expression) {
            return Ok(face.to_string());
        }
        return Err(DomainStateError::bad_request(format!(
            "Unknown ghost face {expression}: use one of {}.",
            GHOST_FACES.join(", ")
        )));
    }
    if let Some(emoji) = face.strip_prefix("emoji:") {
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.chars().count() > 12 || emoji.is_ascii() {
            return Err(DomainStateError::bad_request(
                "Pass one emoji, as emoji:🍜.",
            ));
        }
        return Ok(format!("emoji:{emoji}"));
    }
    if face == "picture" {
        return Ok(face.to_string());
    }
    Err(DomainStateError::bad_request(
        "A face is ghost:<expression>, emoji:<emoji> or picture.",
    ))
}

fn checked_picture(picture: &str) -> Result<&str, DomainStateError> {
    let ok_type = [
        "data:image/png;base64,",
        "data:image/jpeg;base64,",
        "data:image/webp;base64,",
    ]
    .iter()
    .any(|prefix| picture.starts_with(prefix));
    if !ok_type {
        return Err(DomainStateError::bad_request(
            "A picture is a PNG, JPEG or WebP data URL.",
        ));
    }
    if picture.len() > PICTURE_MAX_CHARS {
        return Err(DomainStateError::bad_request(
            "That picture is too big: send a small square one (under 48 KB).",
        ));
    }
    Ok(picture)
}

/// Adds `face`, `picture`, `pinned` and `nextRun` to every presented bot.
pub(super) fn decorate_presented_bots(db: &Connection, bots: &mut HashMap<String, Value>) {
    let left_active = left_active(db);
    for (bot_id, look_json) in bots.iter_mut() {
        let Some(object) = look_json.as_object_mut() else {
            continue;
        };
        let look = read_look(db, bot_id);
        let face = look
            .face
            .filter(|face| !face.is_empty())
            .unwrap_or_else(|| default_face(bot_id));
        if face == "picture" {
            match look.picture.filter(|picture| !picture.is_empty()) {
                Some(picture) => {
                    object.insert("picture".into(), json!(picture));
                    object.insert("face".into(), json!(face));
                }
                None => {
                    object.insert("face".into(), json!(default_face(bot_id)));
                }
            }
        } else {
            object.insert("face".into(), json!(face));
        }
        if look.pinned_at.is_some() {
            object.insert("pinned".into(), json!(true));
        }
        if let Some(next) = next_run(db, bot_id) {
            object.insert("nextRun".into(), next);
        }
        if let Some(at) = left_active.get(bot_id.as_str()) {
            object.insert("leftActiveAt".into(), at.clone());
        }
    }
}

/// Bot id to when the user took it out of Active projects, in the `metadata` table.
const LEFT_ACTIVE_KEY: &str = "gbotsLeftActive";

fn left_active(db: &Connection) -> serde_json::Map<String, Value> {
    match read_metadata(db, LEFT_ACTIVE_KEY) {
        Ok(Value::Object(left)) => left,
        _ => serde_json::Map::new(),
    }
}

/// Its soonest running routine: `{ at, name, schedule }`.
fn next_run(db: &Connection, bot_id: &str) -> Option<Value> {
    let routines = crate::automations::bot_routines(db, bot_id).ok()?;
    routines
        .into_iter()
        .filter(|routine| routine["enabled"].as_bool() == Some(true))
        .filter_map(|routine| {
            let at = routine["nextRunAt"].as_str()?.to_string();
            Some((at, routine))
        })
        .min_by(|left, right| left.0.cmp(&right.0))
        .map(|(at, routine)| {
            json!({
                "at": at,
                "name": routine["name"],
                "schedule": routine["scheduleSentence"],
            })
        })
}

/// The newest reply of a chat, one line, cached until its transcript changes:
/// `{ text, at }` (`at` in milliseconds when the transcript says).
pub(crate) fn last_message(session: &Value) -> Option<Value> {
    type Cache = HashMap<String, (SystemTime, Option<Value>)>;
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let session_id = session.get("sessionId").and_then(Value::as_str)?;
    let stamp = transcript_stamp(session)?;
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some((cached_stamp, value)) = cache.get(session_id) {
        if *cached_stamp == stamp {
            return value.clone();
        }
    }
    let value =
        crate::notification_feed::body::last_assistant_message(session).map(|(text, at)| {
            let line = one_line(&text, LAST_MESSAGE_MAX_CHARS);
            match at {
                Some(at) => json!({ "text": line, "at": at }),
                None => json!({ "text": line }),
            }
        });
    if cache.len() > 512 {
        cache.clear();
    }
    cache.insert(session_id.to_string(), (stamp, value.clone()));
    value
}

fn transcript_stamp(session: &Value) -> Option<SystemTime> {
    use crate::presentation::read_runtime_text;
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Markdown read as one plain line: marks dropped, whitespace folded, cut at `max` characters.
/// Unwraps `<ghostex-page-change>` and strips `<ghostex-system>`/`<ghostex-page-withdrawn>`.
fn one_line(text: &str, max: usize) -> String {
    let cleaned = ghostex_gx_chat_core::transcript::page_change::preview_line(
        &ghostex_gx_chat_core::session::appended_notes::without_added_notes(text),
    );
    let cleaned = ghostex_gx_chat_core::transcript::reference_words::reference_words(&cleaned);
    let cleaned = without_fenced_blocks(&cleaned);
    let plain: String = cleaned
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['#', '>', '-', '*', ' '])
                .replace("**", "")
                .replace('`', "")
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let folded = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if folded.chars().count() <= max {
        return folded;
    }
    let cut: String = folded.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

/// `text` with its fenced blocks left out; a Live page's card is read as the page's title.
fn without_fenced_blocks(text: &str) -> String {
    const FENCE: &str = "```";
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(FENCE) {
        out.push_str(&rest[..start]);
        let block = &rest[start + FENCE.len()..];
        let end = block.find(FENCE).unwrap_or(block.len());
        let title = block[..end]
            .strip_prefix("visual")
            .and_then(|json| serde_json::from_str::<Value>(json.trim()).ok())
            .and_then(|card| Some(card["page"]["title"].as_str()?.to_string()));
        out.push('\n');
        if let Some(title) = title {
            out.push_str(&title);
            out.push('\n');
        }
        rest = block.get(end + FENCE.len()..).unwrap_or_default();
    }
    out + rest
}

/// Whether `session` is its bot's main chat.
pub(crate) fn is_main(session: &Value) -> bool {
    session
        .pointer(&format!(
            "/runtimeSettings/{}/main",
            super::session::CHAT_KEY
        ))
        .and_then(Value::as_bool)
        == Some(true)
}

/// The bot's main chat among its open chats: the one marked main, else the oldest you opened.
fn main_chat(chats: &[Value]) -> Option<&Value> {
    if let Some(main) = chats.iter().find(|chat| is_main(chat)) {
        return Some(main);
    }
    let created = |chat: &Value| {
        chat.get("createdAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    chats
        .iter()
        .filter(|chat| super::session::chat_of(chat).is_some_and(|(_, by)| by == "user"))
        .min_by_key(|chat| created(chat))
}

/// Marks an existing chat as its bot's main one.
fn mark_main(repository: &DomainRepository<'_>, chat: &Value) -> Result<(), DomainStateError> {
    let mut runtime = chat
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(record) = runtime
        .get_mut(super::session::CHAT_KEY)
        .and_then(Value::as_object_mut)
    {
        record.insert("main".into(), json!(true));
    }
    let mut params = Map::new();
    params.insert("projectId".into(), chat["projectId"].clone());
    params.insert("sessionId".into(), chat["sessionId"].clone());
    params.insert("runtimeSettings".into(), Value::Object(runtime));
    repository.update_session(&params)?;
    Ok(())
}

/// The bot's main chat, opened (with `greet`, a hello as its first message) when it has none.
pub(crate) fn open_main(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
    opened_by: &str,
    greet: bool,
) -> Result<(Value, bool), DomainStateError> {
    let chats = super::session::bot_chats(repository, bot)?;
    if let Some(main) = main_chat(&chats) {
        if !is_main(main) {
            mark_main(repository, main)?;
        }
        return Ok((main.clone(), true));
    }
    super::session::create_bot_chat_with(
        state,
        db,
        repository,
        bot,
        &super::session::ChatOpening {
            opened_by,
            task: greet.then_some(GREETING_TASK),
            purpose: Some("chat"),
            title: Some(&bot.name),
            main: true,
            ..Default::default()
        },
    )
}

/// The `/api/gbots` ops this file answers.
pub(super) fn handles(op: &str) -> bool {
    matches!(
        op,
        "setFace" | "pin" | "leaveActive" | "pause" | "openMain" | "clearMain"
    )
}

pub(super) fn run(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    may_manage: bool,
    by: &str,
    op: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if !may_manage {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only you and Ghostex AI can change a GBot's face, pin, pause or main chat."
                .to_string(),
        });
    }
    let bot = require_bot(
        db,
        text(params, "bot").ok_or_else(|| DomainStateError::bad_request("Pass bot."))?,
    )?;
    let answer = match op {
        "setFace" => {
            let face = checked_face(
                text(params, "face").ok_or_else(|| DomainStateError::bad_request("Pass face."))?,
            )?;
            let picture = match (face.as_str(), text(params, "picture")) {
                ("picture", Some(picture)) => Some(checked_picture(picture)?.to_string()),
                ("picture", None) if read_look(db, &bot.bot_id).picture.is_some() => None,
                ("picture", None) => {
                    return Err(DomainStateError::bad_request(
                        "Pass the picture with face picture.",
                    ))
                }
                _ => None,
            };
            match picture {
                Some(picture) => db.execute(
                    "UPDATE gbots_bots SET face = ?2, picture = ?3, updatedAt = ?4 WHERE botId = ?1",
                    rusqlite::params![bot.bot_id, face, picture, now_iso()],
                ),
                None => db.execute(
                    "UPDATE gbots_bots SET face = ?2, updatedAt = ?3 WHERE botId = ?1",
                    rusqlite::params![bot.bot_id, face, now_iso()],
                ),
            }
            .map_err(sql)?;
            json!({ "botId": bot.bot_id, "face": face })
        }
        "pin" => {
            let pinned = params
                .get("pinned")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            db.execute(
                "UPDATE gbots_bots SET pinnedAt = ?2 WHERE botId = ?1",
                rusqlite::params![bot.bot_id, pinned.then(now_iso)],
            )
            .map_err(sql)?;
            json!({ "botId": bot.bot_id, "pinned": pinned })
        }
        "leaveActive" => {
            let mut left = left_active(db);
            // A bot that is gone needs no entry.
            left.retain(|bot_id, _| matches!(read_bot(db, bot_id), Ok(Some(_))));
            left.insert(bot.bot_id.clone(), json!(now_iso()));
            write_metadata(db, LEFT_ACTIVE_KEY, &Value::Object(left))?;
            db.execute(
                "UPDATE gbots_bots SET pinnedAt = NULL WHERE botId = ?1",
                [&bot.bot_id],
            )
            .map_err(sql)?;
            json!({ "botId": bot.bot_id })
        }
        "pause" => {
            // A paused GBot opens no chat and runs no routine (routine_runs.rs, assign.rs).
            let paused = params
                .get("paused")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            db.execute(
                "UPDATE gbots_bots SET pausedAt = ?2, updatedAt = ?3 WHERE botId = ?1",
                rusqlite::params![bot.bot_id, paused.then(now_iso), now_iso()],
            )
            .map_err(sql)?;
            json!({ "botId": bot.bot_id, "paused": paused })
        }
        "openMain" => {
            let greet = params.get("greet").and_then(Value::as_bool) == Some(true);
            let (chat, started) = open_main(state, db, repository, &bot, by, greet)?;
            return Ok(json!({
                "chat": super::session::chat_summary(&state.metadata.server_id, &chat),
                "providerStarted": started,
            }));
        }
        "clearMain" => {
            let opening = super::session::ChatOpening {
                opened_by: by,
                purpose: Some("chat"),
                title: Some(&bot.name),
                main: true,
                ..Default::default()
            };
            super::computer::box_may_start(state, db, &bot, &opening)?;
            let chats = super::session::bot_chats(repository, &bot)?;
            if let Some(main) = main_chat(&chats) {
                super::session::close_chat(
                    state,
                    main["projectId"].as_str().unwrap_or_default(),
                    main["sessionId"].as_str().unwrap_or_default(),
                )?;
            }
            let (chat, started) =
                super::session::create_bot_chat_with(state, db, repository, &bot, &opening)?;
            return Ok(json!({
                "chat": super::session::chat_summary(&state.metadata.server_id, &chat),
                "providerStarted": started,
            }));
        }
        _ => unreachable!("handles() lists the ops"),
    };
    super::presentation::refresh_presented_bots(db);
    if !bot.project_id.is_empty() {
        let _ = crate::server::schedule_presentation_project_delta(
            state,
            db,
            repository,
            &bot.project_id,
            "projectUpdated",
        );
    }
    Ok(answer)
}

#[cfg(test)]
mod page_change_tests {
    use super::one_line;

    #[test]
    fn last_message_one_line_unwraps_page_change_without_raw_tag() {
        let raw = "<ghostex-page-change page=\"0123456789abcdef0123456789abcdef\" title=\"Pricing options\">\n{\n  \"change\": \"Make option B clearer\"\n}\nPublish the new version with: ghostex show <file.html> --replaces 0123456789abcdef0123456789abcdef\n</ghostex-page-change>";
        let line = one_line(raw, 160);
        assert!(!line.contains("<ghostex-page-change"));
        assert_eq!(
            line,
            "Make option B clearer \u{b7} Changes to \u{201c}Pricing options\u{201d}"
        );
    }
}
