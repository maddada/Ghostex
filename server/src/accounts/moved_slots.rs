use super::{
    endpoint::account_id,
    model::{DiscoveredAccount, Registry},
};
use crate::agents::quote_shell_arg;
use rusqlite::{params, Connection};
use serde_json::Value;

/// Cached launch plans that still name the old slot; the next start builds them again.
const CACHED_LAUNCH_KEYS: &[&str] = &["agentLaunchPlan", "agentResumePlan", "agentCommand"];

/// CDXC:AgentProviders 2026-12-12 WHY:
/// A saved account launches its Claude Swap or Codex Swap slot (`selector`), but the user can renumber slots outside Ghostex (`xswap move`, `xswap swap`, `cswap` the same). Ghostex followed only the swaps it ran itself, so after `xswap move 5 1` Settings and `ghostex accounts` showed the account as #1 (they read the helper's list) while session start, switching and Sign in again still used slot 5 and failed with "unknown account" or "needs to be signed in again" (GitHub #1582). An account's id hashes its login identity, which a move keeps, so on every registry read each saved account takes the slot its identity is listed in now, and the sessions bound to it get their account command and cached launch plans rewritten for the new slot. Saved accounts whose login is not listed, or listed in more than one slot, keep their slot.
pub(super) fn apply(db: &Connection, registry: &mut Registry) {
    let snapshot = super::runtime::current_snapshot();
    let mut next = registry.clone();
    let moves = plan(&mut next, &snapshot.accounts);
    if moves.is_empty() {
        return;
    }
    // A failed write leaves the registry as it was; the next read tries again.
    if persist(db, &next, &moves).is_ok() {
        *registry = next;
    }
}

/// One saved account that moved: its id, the slot it was saved with and the slot it is in now.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Move {
    id: String,
    from: String,
    to: String,
}

pub(super) fn plan(registry: &mut Registry, discovered: &[DiscoveredAccount]) -> Vec<Move> {
    let mut moves = Vec::new();
    for saved in &mut registry.accounts {
        if saved.identity.is_empty() {
            continue;
        }
        let mut listed = discovered.iter().filter(|found| {
            found.provider == saved.provider
                && !found.identity.is_empty()
                && account_id(found) == saved.id
        });
        let (Some(found), None) = (listed.next(), listed.next()) else {
            continue;
        };
        if found.selector.is_empty() || found.selector == saved.selector {
            continue;
        }
        moves.push(Move {
            id: saved.id.clone(),
            from: std::mem::replace(&mut saved.selector, found.selector.clone()),
            to: found.selector.clone(),
        });
    }
    moves
}

fn persist(db: &Connection, registry: &Registry, moves: &[Move]) -> Result<(), String> {
    db.execute_batch("SAVEPOINT account_moved_slots")
        .map_err(|e| e.to_string())?;
    let result = (|| {
        super::store::write(db, registry).map_err(|e| e.message)?;
        moves.iter().try_for_each(|moved| move_sessions(db, moved))
    })();
    let end = if result.is_ok() {
        "RELEASE account_moved_slots"
    } else {
        "ROLLBACK TO account_moved_slots; RELEASE account_moved_slots"
    };
    db.execute_batch(end).map_err(|e| e.to_string())?;
    result
}

fn move_sessions(db: &Connection, moved: &Move) -> Result<(), String> {
    let rows = {
        let mut statement = db
            .prepare(
                "SELECT projectId, sessionId, runtimeSettingsJson, launchSettingsJson FROM sessions WHERE instr(runtimeSettingsJson, ?1) > 0",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([&moved.id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        rows
    };
    for (project_id, session_id, runtime, launch) in rows {
        let Ok(mut runtime) = serde_json::from_str::<Value>(&runtime) else {
            continue;
        };
        if !move_runtime(&mut runtime, moved) {
            continue;
        }
        let launch = launch
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .map(|mut launch| {
                if let Some(map) = launch.as_object_mut() {
                    for key in CACHED_LAUNCH_KEYS {
                        map.remove(*key);
                    }
                }
                launch.to_string()
            });
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = ?1, launchSettingsJson = COALESCE(?2, launchSettingsJson) WHERE projectId = ?3 AND sessionId = ?4",
            params![runtime.to_string(), launch, project_id, session_id],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Points a session bound to the moved account at its new slot: `accountSlot` and the
/// `<helper> run <slot> --share-history --` part of its account and agent commands.
fn move_runtime(runtime: &mut Value, moved: &Move) -> bool {
    let Some(map) = runtime.as_object_mut() else {
        return false;
    };
    if map.get("accountId").and_then(Value::as_str) != Some(moved.id.as_str()) {
        return false;
    }
    map.insert("accountSlot".into(), Value::String(moved.to.clone()));
    let old = format!(" run {} --share-history --", quote_shell_arg(&moved.from));
    let new = format!(" run {} --share-history --", quote_shell_arg(&moved.to));
    for key in ["accountCommand", "agentCommand"] {
        if let Some(Value::String(command)) = map.get_mut(key) {
            *command = command.replacen(&old, &new, 1);
        }
    }
    true
}
