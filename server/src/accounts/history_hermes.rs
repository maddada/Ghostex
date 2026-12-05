//! Hermes' token counts for the Usage window (usage_summary.rs): read from the session stores it
//! keeps on the computer, read only, never from a provider.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! UNVERIFIED (no Hermes store on the computer this was written on; from Hermes' source). Hermes
//! keeps a `state.db` per profile (session_chat_hermes.rs `hermes_state_db_paths`) under
//! `$HERMES_HOME`, else `~/.hermes`, and on Windows Hermes' own default `%LOCALAPPDATA%\hermes`.
//! Its `session_model_usage` table keeps, per conversation, model, route and task, running totals
//! that grow with each call: `input_tokens` (uncached), `cache_read_tokens`, `cache_write_tokens`,
//! `output_tokens` (reasoning included), `estimated_cost_usd` and `actual_cost_usd` (the
//! provider's bill when it reports one), `last_seen` (Unix seconds). Hermes records no single
//! call, so each total counts on the day it was last added to. What a conversation's `sessions`
//! row counts beyond its per-model rows (stores from before that table) counts as one more total,
//! as Hermes' own insights page does. Hermes prunes old conversations, so what was read is kept
//! while gxserver runs (usage_summary.rs).
//! SEE-ALSO: session_chat_hermes.rs, session_chat_hermes_status.rs (the same stores),
//! history_opencode.rs (`open_read_only`).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{Local, TimeZone, Utc};
use rusqlite::Connection;

use super::{
    history_opencode::{failed, missing_table, open_read_only},
    history_parser::{Entry, Parts},
};

/// Where Hermes keeps its stores on this computer: `$HERMES_HOME` (else `~/.hermes`), and on
/// Windows also Hermes' own default there, `%LOCALAPPDATA%\hermes`.
fn homes() -> Vec<PathBuf> {
    let mut homes = vec![crate::session_chat_hermes::hermes_home()];
    let configured = std::env::var_os("HERMES_HOME").is_some_and(|home| !home.is_empty());
    if cfg!(windows) && !configured {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            if local.is_absolute() {
                homes.push(local.join("hermes"));
            }
        }
    }
    homes
}

/// Every Hermes store on this computer.
pub(super) fn database_files() -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let mut files = BTreeMap::new();
    let mut partial = false;
    for home in homes() {
        for path in crate::session_chat_hermes::hermes_state_db_paths(&home) {
            match fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => {
                    files.insert(path, metadata);
                }
                Ok(_) => {}
                Err(error) => partial |= error.kind() != io::ErrorKind::NotFound,
            }
        }
    }
    (files, partial)
}

/// One running total: tokens by type and the costs Hermes recorded.
#[derive(Default)]
struct Total {
    parts: Parts,
    estimated: f64,
    actual: f64,
}

impl Total {
    fn from_row(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<Self> {
        let count = |index: usize| -> rusqlite::Result<u64> {
            Ok(row.get::<_, Option<i64>>(index)?.unwrap_or(0).max(0) as u64)
        };
        Ok(Self {
            parts: Parts {
                input: count(first)?,
                cache_read: count(first + 1)?,
                cache_write: count(first + 2)?,
                output: count(first + 3)?,
            },
            estimated: row.get::<_, Option<f64>>(first + 4)?.unwrap_or(0.0),
            actual: row.get::<_, Option<f64>>(first + 5)?.unwrap_or(0.0),
        })
    }

    fn tokens(&self) -> u64 {
        self.parts.input + self.parts.cache_read + self.parts.cache_write + self.parts.output
    }

    /// The provider's bill, else Hermes' estimate; a 0 is not taken as free, since Hermes leaves
    /// both at 0 when it could not price a call.
    fn own_cost(&self) -> Option<f64> {
        [self.actual, self.estimated]
            .into_iter()
            .find(|cost| cost.is_finite() && *cost > 0.0)
    }
}

const COLUMNS: &str = "input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, \
     estimated_cost_usd, actual_cost_usd";

fn entry(
    key: String,
    session: String,
    model: String,
    seconds: f64,
    total: &Total,
) -> Option<Entry> {
    let tokens = total.tokens();
    if tokens == 0 {
        return None;
    }
    let at = Utc.timestamp_opt(seconds as i64, 0).single()?;
    Some(Entry {
        key,
        day: at.with_timezone(&Local).date_naive(),
        tokens,
        sidechain: false,
        at: at.timestamp(),
        model,
        session,
        parts: total.parts,
        own_cost: total.own_cost(),
    })
}

/// Per-model totals since `oldest` (Unix seconds), what each conversation counted in them, and
/// every conversation they name.
fn model_totals(
    connection: &Connection,
    oldest: i64,
    held: &mut HashSet<String>,
) -> rusqlite::Result<(Vec<Entry>, HashMap<String, Total>)> {
    let mut statement = connection.prepare(&format!(
        "SELECT session_id, model, billing_provider, billing_base_url, billing_mode, task, \
         last_seen, {COLUMNS} FROM session_model_usage"
    ))?;
    let mut rows = statement.query([])?;
    let mut entries = Vec::new();
    let mut counted: HashMap<String, Total> = HashMap::new();
    while let Some(row) = rows.next()? {
        let Some(session) = row.get::<_, Option<String>>(0)? else {
            continue;
        };
        held.insert(session.clone());
        let route: Vec<String> = (1..6)
            .map(|index| {
                row.get::<_, Option<String>>(index)
                    .map(Option::unwrap_or_default)
            })
            .collect::<rusqlite::Result<_>>()?;
        let last_seen = row.get::<_, Option<f64>>(6)?.unwrap_or(0.0);
        let total = Total::from_row(row, 7)?;
        let sum = counted.entry(session.clone()).or_default();
        sum.parts.input += total.parts.input;
        sum.parts.cache_read += total.parts.cache_read;
        sum.parts.cache_write += total.parts.cache_write;
        sum.parts.output += total.parts.output;
        if (last_seen as i64) < oldest {
            continue;
        }
        let model = if route[0] == "unknown" {
            String::new()
        } else {
            route[0].clone()
        };
        let key = format!("hermes:{session}:{}", route.join(":"));
        entries.extend(entry(key, session, model, last_seen, &total));
    }
    Ok((entries, counted))
}

/// Every conversation's usage in one Hermes store, with every conversation the store still holds:
/// their totals can shrink or move between rows, so this read replaces what was read of them
/// before, and only conversations Hermes deleted keep their earlier records (usage_summary.rs).
pub(super) fn read(path: &Path, oldest: i64) -> io::Result<(Vec<Entry>, HashSet<String>)> {
    let connection = open_read_only(path)?;
    let mut held = HashSet::new();
    // A store from before the per-model table has only the conversations' own totals; any other
    // failure leaves the store unread rather than counting its conversations' totals twice.
    let (mut entries, counted) = match model_totals(&connection, oldest, &mut held) {
        Ok(read) => read,
        Err(error) if missing_table(&error) => Default::default(),
        Err(error) => return Err(failed(error)),
    };
    let mut statement = connection
        .prepare(&format!(
            "SELECT id, model, COALESCE(ended_at, started_at), {COLUMNS} FROM sessions"
        ))
        .map_err(failed)?;
    let mut rows = statement.query([]).map_err(failed)?;
    while let Some(row) = rows.next().map_err(failed)? {
        let Some(session) = row.get::<_, Option<String>>(0).map_err(failed)? else {
            continue;
        };
        held.insert(session.clone());
        let model: Option<String> = row.get(1).map_err(failed)?;
        let seconds = row.get::<_, Option<f64>>(2).map_err(failed)?.unwrap_or(0.0);
        if (seconds as i64) < oldest {
            continue;
        }
        let total = Total::from_row(row, 3).map_err(failed)?;
        let seen = counted.get(&session);
        let rest = |own: u64, pick: fn(&Parts) -> u64| {
            own.saturating_sub(seen.map(|total| &total.parts).map_or(0, pick))
        };
        let remainder = Total {
            parts: Parts {
                input: rest(total.parts.input, |p| p.input),
                cache_read: rest(total.parts.cache_read, |p| p.cache_read),
                cache_write: rest(total.parts.cache_write, |p| p.cache_write),
                output: rest(total.parts.output, |p| p.output),
            },
            // The conversation's cost covers its per-model rows too, so it counts only when
            // there are none.
            estimated: if seen.is_none() { total.estimated } else { 0.0 },
            actual: if seen.is_none() { total.actual } else { 0.0 },
        };
        let key = format!("hermes:{session}:rest");
        entries.extend(entry(
            key,
            session,
            model.unwrap_or_default(),
            seconds,
            &remainder,
        ));
    }
    Ok((entries, held))
}
