//! `/api/gbotsRemote {main: {op, …}}`: what the user's other computers' gxservers ask this one
//! about GBots and the main computer. Sent only by gxserver itself, never relayed (relay.rs), like
//! the rest of `/api/gbotsRemote`.
//!
//! | op | side | does |
//! | --- | --- | --- |
//! | `count` | any | how many GBots live here, and the move this computer runs |
//! | `create` | main | a New GBot made on another computer (`params`, `asker`) |
//! | `moveStart`, `moveCancel`, `moveSeen` | main | a move card pressed on another computer |
//! | `moveBegin` | leaving | pauses the GBots' routines and lists them (`bots?`) |
//! | `moveBusy` | leaving | whether a GBot's chat is still replying (`bot`) |
//! | `moveExport`, `moveFile` | leaving | the GBot's rows and files (`bot`, `root`, `path`) |
//! | `moveFinish` | leaving | the GBot landed: its chats close and its folder is kept aside |
//! | `moveAbort` | leaving | the move stopped: paused routines run again |

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;

use super::super::endpoint::Asker;
use super::super::record::{list_bots, read_bot, record_change};
use super::state::{self, Leaving};

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn sql(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite GBots error: {error}"),
    }
}

fn not_main(state: &AppState) -> DomainStateError {
    let this = crate::connected_computers::this_computer_name();
    DomainStateError {
        code: "conflict",
        message: match super::status::main_computer(state) {
            Some(main) => format!(
                "{this} isn't your main computer: {} is. Pick the main computer in Settings > Sync.",
                main.name
            ),
            None => format!("{this} isn't your main computer yet. Pick it in Settings > Sync."),
        },
    }
}

fn require_main(state: &AppState) -> Result<(), DomainStateError> {
    match super::status::main_computer(state) {
        Some(main) if main.this_computer => Ok(()),
        _ => Err(not_main(state)),
    }
}

pub(crate) fn run(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    from_server: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    // The asking computer's copy of the pick, so a pick made there a moment ago counts here
    // before the next sync round brings it (CDXC:GBots 2026-12-11 in settings_sync/group_view.rs).
    if let Some(pick) = params.get("pick").filter(|pick| pick.is_object()) {
        if crate::settings_sync::take_main_computer_pick(state, pick) {
            super::status::forget_group();
            super::status::refresh_soon();
        }
    }
    match text(params, "op").unwrap_or("count") {
        "count" => {
            let names: Vec<String> = list_bots(db)?.into_iter().map(|bot| bot.name).collect();
            Ok(json!({
                "serverId": state.metadata.server_id,
                "name": crate::connected_computers::this_computer_name(),
                "bots": names.len(),
                "names": names,
                "move": state::read(&state.paths).job.map(|job| json!(job)),
                "done": state::read(&state.paths).done.map(|job| json!(job)),
            }))
        }
        "create" => {
            require_main(state)?;
            let asker = match text(params, "asker") {
                Some("chief") => Asker::Chief,
                Some("owner") => Asker::OwnerDevice,
                _ => Asker::Terminal,
            };
            let create = params
                .get("params")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            super::super::endpoint::create_op(state, db, repository, asker, &create)
        }
        "moveStart" => {
            require_main(state)?;
            let bots = chosen(params);
            super::job::start(state, from_server, text(params, "fromName"), bots)?;
            Ok(json!({ "started": true }))
        }
        "moveCancel" => {
            require_main(state)?;
            super::job::cancel(state);
            Ok(json!({ "cancelled": true }))
        }
        "moveSeen" => {
            state::update(&state.paths, |main| main.done = None);
            Ok(json!({ "seen": true }))
        }
        "moveBegin" => begin(state, db, chosen(params)),
        "moveBusy" => {
            let bot = read_bot(db, text(params, "bot").unwrap_or_default())?
                .ok_or_else(|| DomainStateError::not_found("That GBot is no longer here."))?;
            let now = crate::coordinators::now_iso();
            let busy = super::super::session::bot_chats(repository, &bot)?
                .iter()
                .any(|chat| crate::presentation::presentation_activity(chat, &now) == "working");
            Ok(json!({ "busy": busy }))
        }
        "moveExport" => {
            let bot_id = text(params, "bot").unwrap_or_default();
            let was_enabled = state::read(&state.paths)
                .leaving
                .get(bot_id)
                .map(|leaving| leaving.paused_routines.clone())
                .unwrap_or_default();
            super::bundle::export(&state.paths, db, bot_id, &was_enabled)
        }
        "moveFile" => super::bundle::read_file(
            &state.paths,
            text(params, "bot").unwrap_or_default(),
            text(params, "root").unwrap_or_default(),
            text(params, "path").unwrap_or_default(),
        ),
        "moveFinish" => finish(
            state,
            db,
            repository,
            text(params, "bot").unwrap_or_default(),
            from_server,
        ),
        "moveAbort" => {
            abort(&state.paths, db, chosen(params).as_deref());
            Ok(json!({ "aborted": true }))
        }
        _ => Err(DomainStateError::bad_request("Unknown main computer call.")),
    }
}

fn chosen(params: &Map<String, Value>) -> Option<Vec<String>> {
    params.get("bots").and_then(Value::as_array).map(|ids| {
        ids.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    })
}

/// The GBots leaving here: their running routines pause until they land on the main computer, so
/// no routine runs twice.
fn begin(
    state: &AppState,
    db: &Connection,
    bots: Option<Vec<String>>,
) -> Result<Value, DomainStateError> {
    let leaving: Vec<_> = list_bots(db)?
        .into_iter()
        .filter(|bot| {
            // By id, or by name (the GBots space's Choose GBots… names them).
            bots.as_ref().is_none_or(|ids| {
                ids.iter()
                    .any(|id| *id == bot.bot_id || id.eq_ignore_ascii_case(&bot.name))
            })
        })
        .collect();
    let mut listed = Vec::new();
    for bot in &leaving {
        let mut statement = db
            .prepare("SELECT automationId FROM automations WHERE ownerBotId = ?1 AND enabled = 1")
            .map_err(sql)?;
        let running: Vec<String> = statement
            .query_map([&bot.bot_id], |row| row.get(0))
            .map_err(sql)?
            .collect::<Result<_, _>>()
            .map_err(sql)?;
        db.execute(
            "UPDATE automations SET enabled = 0 WHERE ownerBotId = ?1",
            [&bot.bot_id],
        )
        .map_err(sql)?;
        state::update(&state.paths, |main| {
            let entry = main.leaving.entry(bot.bot_id.clone()).or_insert(Leaving {
                paused_routines: Vec::new(),
                since_ms: state::now_ms(),
            });
            for id in running {
                if !entry.paused_routines.contains(&id) {
                    entry.paused_routines.push(id);
                }
            }
        });
        listed.push(json!({ "botId": bot.bot_id, "name": bot.name }));
    }
    Ok(json!({ "bots": listed }))
}

/// A stopped move: the routines paused for it run again here.
pub(super) fn abort(paths: &crate::paths::GxserverPaths, db: &Connection, bots: Option<&[String]>) {
    let restored = state::update(paths, |main| {
        let ids: Vec<String> = main
            .leaving
            .keys()
            .filter(|id| bots.is_none_or(|chosen| chosen.contains(id)))
            .cloned()
            .collect();
        ids.into_iter()
            .filter_map(|id| main.leaving.remove(&id))
            .flat_map(|leaving| leaving.paused_routines)
            .collect::<Vec<_>>()
    });
    for id in restored {
        let _ = db.execute(
            "UPDATE automations SET enabled = 1 WHERE automationId = ?1",
            [&id],
        );
    }
}

/// The GBot landed on the main computer: its chats here close, its rows go, and its folder and
/// memory journal are kept aside in `<app data>/gbots/moved/` (never deleted).
fn finish(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot_id: &str,
    main_server: &str,
) -> Result<Value, DomainStateError> {
    let Some(bot) = read_bot(db, bot_id)? else {
        return Ok(json!({ "finished": true }));
    };
    for chat in super::super::session::bot_chats(repository, &bot)? {
        let text = |key: &str| {
            chat.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let _ = super::super::session::close_chat(state, &text("projectId"), &text("sessionId"));
    }
    let _ = super::super::computer::close_remote_chats(db, &bot.bot_id);
    if let Some(project) = super::super::project::bot_project(repository, &bot)? {
        if let Some(project_id) = project.get("projectId").and_then(Value::as_str) {
            super::super::project::remove_bot_project(state, db, repository, project_id)?;
        }
    }
    for statement in [
        "DELETE FROM automations WHERE ownerBotId = ?1",
        "DELETE FROM gbots_bot_keys WHERE botId = ?1",
        "DELETE FROM gbots_day_watch WHERE botId = ?1",
        "DELETE FROM gbots_problems WHERE botId = ?1",
    ] {
        db.execute(statement, [&bot.bot_id]).map_err(sql)?;
    }
    super::super::record::delete_bot(db, &bot.bot_id)?;
    super::super::departments::sync_leads(db)?;
    record_change(
        db,
        "botMovedAway",
        &bot.bot_id,
        Some(&bot),
        None,
        &format!("computer:{main_server}"),
    )?;
    state::update(&state.paths, |main| {
        main.leaving.remove(&bot.bot_id);
    });
    super::super::presentation::refresh_presented_bots(db);
    super::super::brief::refresh_all_instruction_files(&state.paths, db);
    let kept = super::super::folder::gbots_dir(&state.paths)
        .join("moved")
        .join(format!("{}-{}", bot.bot_id, state::now_ms()));
    let _ = std::fs::create_dir_all(&kept);
    let folder = super::super::folder::bot_folder(&state.paths, &bot.bot_id);
    if folder.exists() {
        let _ = std::fs::rename(&folder, kept.join("folder"));
    }
    let journal = super::super::memory::journal_path(&state.paths, &bot.bot_id);
    if journal.exists() {
        let _ = std::fs::rename(&journal, kept.join("journal.ndjson"));
    }
    Ok(json!({ "finished": true, "keptAt": kept }))
}
