//! What a chat had when lanes went away. Up to 14.2.0 a lane could be in another Space than its
//! project, and its chats used that Space's accounts, apps and browser sign-ins. Now a chat is in
//! its project's Space, so without this an update would have moved it to other accounts by itself.
//!
//! CDXC:Islands 2026-12-25 WHY:
//! The first start with one strip per project notes the lane's Space on every chat (and for the pages of every project) that would get something else. Only then: a chat made later follows its project's Space, as in Ghostex Classic. The note says which Space it stands in for, so it ends by itself once the user takes the chat or its project to another Space. 14.2.0 ignores it and reads the lanes, which are still saved.

use std::collections::HashMap;

use ghostex_gx_core::flow_lanes::{FlowDocument, FlowHolds, FlowKeptSpace};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::domain::{sql_error, DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;

use super::space::{ChatSpace, Here};

/// A chat's note in its `runtimeSettings`: a [`FlowKeptSpace`].
pub(crate) const KEPT_KEY: &str = "flowSpaceKept";

/// `{"projects": {<project id>: <FlowKeptSpace>}}`, there once this computer has noted them all.
const METADATA_KEY: &str = "flowSpacesKept";

/// Runs with gxserver's start, before anything can start a chat.
pub(crate) fn keep_spaces_at_startup(paths: &GxserverPaths, server_id: &str) {
    if let Ok(db) = crate::storage::open_gxserver_database(paths) {
        // One that failed is tried again with the next start.
        let _ = keep_spaces(&db, paths, server_id);
    }
}

/// Returns how many chats and projects keep a Space.
fn keep_spaces(
    db: &Connection,
    paths: &GxserverPaths,
    server_id: &str,
) -> Result<(usize, usize), DomainStateError> {
    let settings = crate::shared_settings_file::read_shared_settings_checked(paths);
    if settings.is_err() || stored(db)?.is_some() {
        return Ok((0, 0));
    }
    let lanes = Here::read_lanes(db, paths);
    let strips = Here::read(db, paths, FlowDocument::for_strips);
    let mut chats = Vec::new();
    let mut projects = HashMap::new();
    if let Some((lanes, strips)) = lanes.zip(strips) {
        for session in DomainRepository::new(db, server_id).list_sessions(None)? {
            let had = lanes.space_of(db, &session, None);
            let gets = strips.space_of(db, &session, None);
            if had.as_ref().map(|had| &had.holds) != gets.as_ref().map(|gets| &gets.holds) {
                chats.push((session, kept(had, gets)));
            }
        }
        for project in strips.projects() {
            let had = lanes.space_of_project(project);
            let gets = strips.space_of_project(project);
            if sign_ins(&had) != sign_ins(&gets) {
                projects.insert(project.clone(), kept(had, gets));
            }
        }
    }
    let count = (chats.len(), projects.len());
    let transaction = db.unchecked_transaction().map_err(sql_error)?;
    for (session, kept) in chats {
        // Not through the repository, which would make every one of them the last one used.
        transaction
            .execute(
                "UPDATE sessions SET runtimeSettingsJson = \
                 json_set(COALESCE(runtimeSettingsJson, '{}'), ?1, json(?2)) \
                 WHERE projectId = ?3 AND sessionId = ?4",
                params![
                    format!("$.{KEPT_KEY}"),
                    json!(kept).to_string(),
                    session["projectId"].as_str(),
                    session["sessionId"].as_str(),
                ],
            )
            .map_err(sql_error)?;
    }
    transaction
        .execute(
            "INSERT OR REPLACE INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)",
            params![
                METADATA_KEY,
                json!({ "projects": projects }).to_string(),
                crate::coordinators::now_iso()
            ],
        )
        .map_err(sql_error)?;
    transaction.commit().map_err(sql_error)?;
    super::space::forget();
    Ok(count)
}

fn sign_ins(space: &Option<ChatSpace>) -> Option<&ghostex_gx_core::flow_lanes::FlowBrowser> {
    let holds: Option<&FlowHolds> = space.as_ref().map(|space| &space.holds);
    holds.map(|holds| &holds.browser)
}

fn kept(had: Option<ChatSpace>, gets: Option<ChatSpace>) -> FlowKeptSpace {
    FlowKeptSpace {
        space: had.map(|had| had.space),
        instead_of: gets.map(|gets| gets.space),
    }
}

/// The projects whose pages keep a Space's sign-ins, by id.
pub(super) fn kept_projects(db: &Connection) -> HashMap<String, FlowKeptSpace> {
    let stored = stored(db).ok().flatten().unwrap_or_default();
    serde_json::from_value(stored["projects"].clone()).unwrap_or_default()
}

fn stored(db: &Connection) -> Result<Option<Value>, DomainStateError> {
    let text: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [METADATA_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql_error)?;
    Ok(text.map(|text| serde_json::from_str(&text).unwrap_or_default()))
}

#[cfg(test)]
#[path = "kept_spaces_tests.rs"]
mod tests;
