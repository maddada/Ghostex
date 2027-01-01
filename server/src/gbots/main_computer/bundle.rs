//! A GBot packed on the computer it leaves and unpacked on the main computer: its record, its
//! department, its routines with their schedules, its day watch, API keys, assignments and change
//! journal as table rows, and its folder and memory journal as files fetched one by one.
//!
//! Rows travel as `{column: value}` and are written back with the columns both computers know, so
//! a computer a release ahead or behind still moves its GBots.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Map, Number, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::server::AppState;

use super::super::folder::{bot_folder, gbots_dir, INSTRUCTION_FILES, PREFERENCES_FILE};
use super::super::record::{list_bots, read_bot, record_change, Bot};

/// A file bigger than this stays behind (listed in the move's note): one call carries one file.
pub(super) const FILE_MAX_BYTES: u64 = 24 * 1024 * 1024;

fn sql(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite GBots error: {error}"),
    }
}

fn json_of(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => Value::Number(number.into()),
        ValueRef::Real(number) => Number::from_f64(number).map_or(Value::Null, Value::Number),
        ValueRef::Text(text) => Value::String(String::from_utf8_lossy(text).to_string()),
        ValueRef::Blob(bytes) => {
            json!({ "$b64": base64::engine::general_purpose::STANDARD.encode(bytes) })
        }
    }
}

fn sql_of(value: &Value) -> SqlValue {
    match value {
        Value::Null => SqlValue::Null,
        Value::Bool(flag) => SqlValue::Integer(*flag as i64),
        Value::Number(number) => number
            .as_i64()
            .map(SqlValue::Integer)
            .or_else(|| number.as_f64().map(SqlValue::Real))
            .unwrap_or(SqlValue::Null),
        Value::String(text) => SqlValue::Text(text.clone()),
        Value::Object(object) => object
            .get("$b64")
            .and_then(Value::as_str)
            .and_then(|text| base64::engine::general_purpose::STANDARD.decode(text).ok())
            .map(SqlValue::Blob)
            .unwrap_or_else(|| SqlValue::Text(value.to_string())),
        Value::Array(_) => SqlValue::Text(value.to_string()),
    }
}

/// Every row `query` finds, as `{column: value}`.
pub(super) fn rows(
    db: &Connection,
    query: &str,
    params: &[&str],
) -> Result<Vec<Map<String, Value>>, DomainStateError> {
    let mut statement = db.prepare(query).map_err(sql)?;
    let columns: Vec<String> = statement
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut found = statement
        .query(params_from_iter(params.iter()))
        .map_err(sql)?;
    let mut out = Vec::new();
    while let Some(row) = found.next().map_err(sql)? {
        let mut object = Map::new();
        for (index, column) in columns.iter().enumerate() {
            object.insert(column.clone(), json_of(row.get_ref(index).map_err(sql)?));
        }
        out.push(object);
    }
    Ok(out)
}

fn table_columns(db: &Connection, table: &str) -> Result<Vec<String>, DomainStateError> {
    let mut statement = db
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(sql)?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(sql)?;
    names.collect::<Result<Vec<_>, _>>().map_err(sql)
}

/// Writes `row` into `table` with the columns this computer's table has; `INSERT OR IGNORE`, so a
/// row already here (a move tried again) stays as it is.
pub(super) fn insert_row(
    db: &Connection,
    table: &str,
    row: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let known = table_columns(db, table)?;
    let columns: Vec<&String> = known
        .iter()
        .filter(|column| row.contains_key(*column))
        .collect();
    if columns.is_empty() {
        return Ok(());
    }
    let names = columns
        .iter()
        .map(|column| format!("\"{column}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let marks = (1..=columns.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let values: Vec<SqlValue> = columns.iter().map(|column| sql_of(&row[*column])).collect();
    db.execute(
        &format!("INSERT OR IGNORE INTO {table} ({names}) VALUES ({marks})"),
        params_from_iter(values.iter()),
    )
    .map_err(sql)?;
    Ok(())
}

/// One file of a moving GBot: `root` is `bot` (its folder), `journal` (its memory journal) or
/// `gbots` (the shared preferences).
fn file_entry(root: &str, path: &str, size: u64) -> Value {
    json!({ "root": root, "path": path, "size": size })
}

fn walk(folder: &Path, base: &Path, out: &mut Vec<Value>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            walk(&path, base, out);
        } else if kind.is_file() {
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            // Ghostex writes the instruction files again on the main computer.
            if INSTRUCTION_FILES.contains(&relative.as_str()) {
                continue;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or_default();
            out.push(file_entry("bot", &relative, size));
        }
    }
}

/// The folder a file of `root` lives under, here.
pub(super) fn root_folder(paths: &GxserverPaths, bot_id: &str, root: &str) -> Option<PathBuf> {
    match root {
        "bot" => Some(bot_folder(paths, bot_id)),
        "journal" => Some(gbots_dir(paths).join("journal")),
        "gbots" => Some(gbots_dir(paths)),
        _ => None,
    }
}

/// `path` under `root`, refused when it would leave that folder.
pub(super) fn safe_path(
    paths: &GxserverPaths,
    bot_id: &str,
    root: &str,
    path: &str,
) -> Option<PathBuf> {
    let base = root_folder(paths, bot_id, root)?;
    let relative = Path::new(path);
    if path.is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    Some(base.join(relative))
}

/// Packs `bot_id` on the computer it leaves (its routines already paused: `was_enabled` names the
/// ones that ran before the move).
pub(super) fn export(
    paths: &GxserverPaths,
    db: &Connection,
    bot_id: &str,
    was_enabled: &[String],
) -> Result<Value, DomainStateError> {
    let bot = rows(db, "SELECT * FROM gbots_bots WHERE botId = ?1", &[bot_id])?
        .into_iter()
        .next()
        .ok_or_else(|| DomainStateError::not_found("That GBot is no longer on this computer."))?;
    let department = match bot.get("departmentId").and_then(Value::as_str) {
        Some(id) => rows(
            db,
            "SELECT * FROM gbots_departments WHERE departmentId = ?1",
            &[id],
        )?
        .into_iter()
        .next(),
        None => None,
    };
    let routines = rows(
        db,
        "SELECT * FROM automations WHERE ownerBotId = ?1",
        &[bot_id],
    )?;
    let routine_checks = rows(
        db,
        "SELECT c.* FROM gbots_routine_checks c JOIN automations a \
         ON a.automationId = c.automationId WHERE a.ownerBotId = ?1",
        &[bot_id],
    )?;
    let day_watch = rows(
        db,
        "SELECT * FROM gbots_day_watch WHERE botId = ?1",
        &[bot_id],
    )?;
    let keys = rows(
        db,
        "SELECT * FROM gbots_bot_keys WHERE botId = ?1",
        &[bot_id],
    )?;
    let assignments = rows(
        db,
        "SELECT * FROM gbots_assignments WHERE botId = ?1",
        &[bot_id],
    )?;
    let changes = rows(
        db,
        "SELECT * FROM gbots_changes WHERE subjectId = ?1",
        &[bot_id],
    )?;
    let mut files = Vec::new();
    let folder = bot_folder(paths, bot_id);
    walk(&folder, &folder, &mut files);
    let journal = super::super::memory::journal_path(paths, bot_id);
    if let Ok(meta) = std::fs::metadata(&journal) {
        files.push(file_entry(
            "journal",
            &format!("{bot_id}.ndjson"),
            meta.len(),
        ));
    }
    let preferences = gbots_dir(paths).join(PREFERENCES_FILE);
    if let Ok(meta) = std::fs::metadata(&preferences) {
        files.push(file_entry("gbots", PREFERENCES_FILE, meta.len()));
    }
    Ok(json!({
        "bot": bot,
        "department": department,
        "routines": routines,
        "routineChecks": routine_checks,
        "wasEnabled": was_enabled,
        "dayWatch": day_watch,
        "keys": keys,
        "assignments": assignments,
        "changes": changes,
        "files": files,
    }))
}

/// One file of a moving GBot, base64.
pub(super) fn read_file(
    paths: &GxserverPaths,
    bot_id: &str,
    root: &str,
    path: &str,
) -> Result<Value, DomainStateError> {
    let file = safe_path(paths, bot_id, root, path)
        .ok_or_else(|| DomainStateError::bad_request("That file isn't part of the GBot."))?;
    let bytes = std::fs::read(&file).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not read {path}: {error}"),
    })?;
    Ok(json!({ "data": base64::engine::general_purpose::STANDARD.encode(bytes) }))
}

/// A name no GBot here has: the moving GBot's own, else "<name> 2", "<name> 3", ….
fn free_name(db: &Connection, name: &str) -> Result<String, DomainStateError> {
    let taken: Vec<String> = list_bots(db)?
        .into_iter()
        .map(|bot| bot.name.to_lowercase())
        .collect();
    if !taken.contains(&name.to_lowercase()) {
        return Ok(name.to_string());
    }
    let mut number = 2;
    loop {
        let candidate = format!("{name} {number}");
        if !taken.contains(&candidate.to_lowercase()) {
            return Ok(candidate);
        }
        number += 1;
    }
}

fn object_rows(bundle: &Value, key: &str) -> Vec<Map<String, Value>> {
    bundle[key]
        .as_array()
        .map(|rows| rows.iter().filter_map(Value::as_object).cloned().collect())
        .unwrap_or_default()
}

/// What landing a GBot here did.
pub(super) struct Landed {
    pub(super) name: String,
    pub(super) renamed: bool,
}

/// Unpacks a GBot on the main computer. `files` holds each fetched file by `(root, path)`;
/// `source` is the computer it left. Tried again, a GBot that landed whole is kept as it is, and
/// one whose landing stopped halfway gets the rest: the caller then has the other computer delete
/// its copy, so answering for half a GBot would lose its routines and keys.
pub(super) fn land(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    bundle: &Value,
    files: &BTreeMap<(String, String), Vec<u8>>,
    source: &str,
) -> Result<Landed, DomainStateError> {
    let mut bot_row = bundle["bot"]
        .as_object()
        .cloned()
        .ok_or_else(|| DomainStateError::bad_request("The move carried no GBot."))?;
    let bot_id = bot_row
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if !bot_id.starts_with("b_") {
        return Err(DomainStateError::bad_request("The move carried no GBot."));
    }
    let original = bot_row
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("GBot")
        .to_string();
    if let Some(bot) = read_bot(db, &bot_id)? {
        if !landed_whole(db, &bot_id, bundle)? {
            land_rows(state, db, repository, bot.clone(), bundle, source)?;
        }
        return Ok(Landed {
            renamed: bot.name != original,
            name: bot.name,
        });
    }
    let name = free_name(db, &original)?;
    bot_row.insert("name".into(), json!(name));
    bot_row.insert("projectId".into(), json!(""));
    // It ran on the computer it left ("this"), which is now the main computer's own place, or on
    // this very computer: both mean here now. Another connected computer or a Cloud Box stays.
    let main_place = format!("computer:{}", state.metadata.server_id);
    let computer = bot_row
        .get("computer")
        .and_then(Value::as_str)
        .unwrap_or("this")
        .to_string();
    if computer == "this" || computer == main_place {
        bot_row.insert("computer".into(), json!("this"));
        bot_row.insert("computerName".into(), Value::Null);
        bot_row.insert("computerFolder".into(), Value::Null);
    }
    // Its department: the one here with the same id or name, else the one it brings.
    if let Some(department) = bundle["department"].as_object() {
        let id = department
            .get("departmentId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let name = department
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let here: Option<String> = db
            .query_row(
                "SELECT departmentId FROM gbots_departments WHERE departmentId = ?1 \
                 OR name = ?2 COLLATE NOCASE LIMIT 1",
                [id, name],
                |row| row.get(0),
            )
            .ok();
        match here {
            Some(here) => {
                bot_row.insert("departmentId".into(), json!(here));
            }
            None => {
                let mut department = department.clone();
                if department.get("leadBotId").and_then(Value::as_str) != Some(bot_id.as_str()) {
                    department.insert("leadBotId".into(), Value::Null);
                }
                insert_row(db, "gbots_departments", &department)?;
            }
        }
    } else {
        bot_row.insert("departmentId".into(), Value::Null);
        bot_row.insert("isLead".into(), json!(0));
    }
    // Files first: the folder becomes the GBot's project.
    for ((root, path), bytes) in files {
        if root == "gbots" {
            // The shared preferences come along only when this computer has none yet.
            let here = gbots_dir(&state.paths).join(PREFERENCES_FILE);
            let empty = std::fs::read_to_string(&here).map_or(true, |text| text.trim().is_empty());
            if !empty {
                continue;
            }
        }
        let Some(target) = safe_path(&state.paths, &bot_id, root, path) else {
            continue;
        };
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&target, bytes).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("Could not write {path}: {error}"),
        })?;
        crate::platform::owner_only::restrict_file(&target);
    }
    insert_row(db, "gbots_bots", &bot_row)?;
    let bot = read_bot(db, &bot_id)?
        .ok_or_else(|| DomainStateError::bad_request("The GBot could not be added here."))?;
    land_rows(state, db, repository, bot, bundle, source)?;
    Ok(Landed {
        renamed: name != original,
        name,
    })
}

/// Whether an earlier try landed all of the GBot: `land_rows` journals `botMoved` together with
/// the rows, and the bundle carries the ones of earlier moves.
fn landed_whole(db: &Connection, bot_id: &str, bundle: &Value) -> Result<bool, DomainStateError> {
    let earlier = object_rows(bundle, "changes");
    let moves = rows(
        db,
        "SELECT changeId FROM gbots_changes WHERE subjectId = ?1 AND kind = 'botMoved'",
        &[bot_id],
    )?;
    Ok(moves.iter().any(|here| {
        !earlier
            .iter()
            .any(|change| change.get("changeId") == here.get("changeId"))
    }))
}

/// Everything of a GBot after its record and files: its project, then its routines, keys, day
/// watch, assignments and changes, all of them or none.
fn land_rows(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    mut bot: Bot,
    bundle: &Value,
    source: &str,
) -> Result<(), DomainStateError> {
    let folder = super::super::folder::create_folder(&state.paths, &bot).map_err(|error| {
        DomainStateError {
            code: "internalError",
            message: format!("Could not create the GBot's folder: {error}"),
        }
    })?;
    super::super::presentation::refresh_presented_bots(db);
    let project = match super::super::project::bot_project(repository, &bot)?.map_or_else(
        || super::super::project::add_bot_project(state, db, repository, &bot, &folder),
        Ok,
    ) {
        Ok(project) => project,
        Err(error) => {
            let _ = super::super::record::delete_bot(db, &bot.bot_id);
            super::super::presentation::refresh_presented_bots(db);
            return Err(error);
        }
    };
    bot.project_id = project
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    super::super::record::update_bot(db, &bot)?;
    let landing = db.unchecked_transaction().map_err(sql)?;
    // Routines keep their ids and schedules; the ones that ran before the move run again here.
    let was_enabled: Vec<String> = bundle["wasEnabled"]
        .as_array()
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for mut routine in object_rows(bundle, "routines") {
        let id = routine
            .get("automationId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        routine.insert("projectId".into(), json!(bot.project_id));
        routine.insert("enabled".into(), json!(was_enabled.contains(&id) as i64));
        insert_row(db, "automations", &routine)?;
    }
    for mut check in object_rows(bundle, "routineChecks") {
        // Its standing chat stays on the computer it left.
        check.insert("standingChatKey".into(), Value::Null);
        insert_row(db, "gbots_routine_checks", &check)?;
    }
    for row in object_rows(bundle, "dayWatch") {
        insert_row(db, "gbots_day_watch", &row)?;
    }
    for key in ["keys", "assignments", "changes"] {
        let table = match key {
            "keys" => "gbots_bot_keys",
            "assignments" => "gbots_assignments",
            _ => "gbots_changes",
        };
        for row in object_rows(bundle, key) {
            insert_row(db, table, &row)?;
        }
    }
    super::super::departments::sync_leads(db)?;
    let by = format!("computer:{source}");
    record_change(db, "botMoved", &bot.bot_id, None, Some(&bot), &by)?;
    landing.commit().map_err(sql)?;
    super::super::presentation::refresh_presented_bots(db);
    super::super::brief::refresh_all_instruction_files(&state.paths, db);
    crate::server::schedule_presentation_project_delta(
        state,
        db,
        repository,
        &bot.project_id,
        "projectUpdated",
    )
}
