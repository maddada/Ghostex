//! Tags withdrawn from the terminal, and when each tag was last asked.

use super::*;

/// Question tags explicitly withdrawn via CLI (`ghostex question withdraw` /
/// `ghostex coordinator withdraw`), stored as `{ "Q977": <epoch_ms> }` so transcript forms, pasted
/// pages, and unpasted/imported Live pages stay withdrawn across sweeps and restarts without
/// requiring a transcript ` ```questions ` withdrawal block.
pub(super) const WITHDRAWN_TAGS_KEY: &str = "sessionChatWithdrawnTags";
/// How many CLI-withdrawn tags a session keeps at most; the oldest timestamps are dropped first.
const WITHDRAWN_TAGS_LIMIT: usize = 500;

/// Serializes concurrent `record_withdrawn_tags` updates so parallel CLI calls never drop sibling
/// withdrawn tags.
static WITHDRAWN_TAGS_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Per-tag latest transcript timestamps (`TAG -> Option<epoch_ms>`), kept in memory on [`Ledger`].
#[derive(Clone, Debug, Default)]
pub(super) struct TranscriptTagTimes {
    pub(super) withdrawn: HashMap<String, Option<i64>>,
    pub(super) asked: HashMap<String, Option<i64>>,
    pub(super) said: HashMap<String, Option<i64>>,
}

impl TranscriptTagTimes {
    pub(super) fn note(&mut self, found: &[Found], at: Option<i64>) {
        for item in found {
            match item {
                Found::Withdraw(tags) => {
                    for tag in tags {
                        record_tag_time(&mut self.withdrawn, tag, at);
                    }
                }
                Found::Asker(asker) => {
                    let asker_at = asker.at.or(at);
                    for tag in &asker.tags {
                        record_tag_time(&mut self.asked, tag, asker_at);
                    }
                }
                Found::Said(tags) => {
                    for tag in tags {
                        record_tag_time(&mut self.said, tag, at);
                    }
                }
                Found::Answers(..) | Found::OutsideAnswers { .. } => {}
            }
        }
    }
}

pub(super) fn record_tag_time(map: &mut HashMap<String, Option<i64>>, tag: &str, at: Option<i64>) {
    let key = tag.trim().to_ascii_uppercase();
    if key.is_empty() {
        return;
    }
    map.entry(key)
        .and_modify(|prev| match (*prev, at) {
            (Some(old), Some(new)) if new > old => *prev = Some(new),
            (None, Some(new)) => *prev = Some(new),
            _ => {}
        })
        .or_insert(at);
}

pub(super) fn time_at_or_after(event: Option<i64>, anchor: Option<i64>) -> bool {
    match (event, anchor) {
        (Some(ev), Some(an)) => ev >= an,
        (None, _) | (_, None) => true,
    }
}

pub(super) fn strict_time_at_or_after(event: Option<i64>, anchor: Option<i64>) -> bool {
    match (event, anchor) {
        (Some(ev), Some(an)) => ev >= an,
        (None, None) => true,
        _ => false,
    }
}

/// CLI-withdrawn question tags for `(project_id, session_id)` (`UPPER_TAG -> epoch_ms`).
pub(crate) fn read_withdrawn_tags(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashMap<String, i64> {
    read_setting(db, project_id, session_id, WITHDRAWN_TAGS_KEY)
        .and_then(|val| val.as_object().cloned())
        .map(|map| {
            map.into_iter()
                .filter_map(|(tag, ts)| {
                    let upper = tag.trim().to_ascii_uppercase();
                    (!upper.is_empty()).then_some(ts.as_i64().map(|ms| (upper, ms)))?
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Records `tags` as explicitly withdrawn at `at_ms` on `(project_id, session_id)`.
pub(crate) fn record_withdrawn_tags(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    tags: &[String],
    at_ms: i64,
) -> anyhow::Result<bool> {
    if tags.is_empty() {
        return Ok(false);
    }
    let _guard = WITHDRAWN_TAGS_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut map = read_withdrawn_tags(db, project_id, session_id);
    let mut changed = false;
    for raw in tags {
        let upper = raw.trim().to_ascii_uppercase();
        if upper.is_empty() {
            continue;
        }
        let slot = map.entry(upper).or_insert(i64::MIN);
        if at_ms > *slot {
            *slot = at_ms;
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    if map.len() > WITHDRAWN_TAGS_LIMIT {
        let mut pairs: Vec<(String, i64)> = map.into_iter().collect();
        pairs.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let drop_count = pairs.len() - WITHDRAWN_TAGS_LIMIT;
        map = pairs.into_iter().skip(drop_count).collect();
    }
    let encoded = serde_json::to_string(&map)?;
    db.execute(
        &format!(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{WITHDRAWN_TAGS_KEY}', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#
        ),
        rusqlite::params![project_id, session_id, encoded],
    )?;
    Ok(true)
}

/// Persisted CLI withdrawals merged with the session's in-memory transcript `Found::Withdraw`
/// timestamps (`UPPER_TAG -> Option<epoch_ms>`). Never blocks waiting on transcript file I/O.
pub(crate) fn effective_withdrawn_tags(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashMap<String, Option<i64>> {
    let mut merged: HashMap<String, Option<i64>> = read_withdrawn_tags(db, project_id, session_id)
        .into_iter()
        .map(|(tag, ts)| (tag, Some(ts)))
        .collect();
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let entry = ledgers()
        .lock()
        .ok()
        .and_then(|map| map.get(&ledger_key).cloned());
    if let Some(entry) = entry {
        if let Ok(ledger) = entry.lock() {
            for (tag, ts) in &ledger.tag_times.withdrawn {
                record_tag_time(&mut merged, tag, *ts);
            }
        }
    }
    merged
}

/// Applies explicit CLI tag withdrawals (`sessionChatWithdrawnTags`) onto settled askers so
/// transcript forms and pasted pages drop withdrawn tags in `open`, `index`, and `tag_outcomes`.
pub(super) fn apply_cli_withdrawals(
    askers: &mut [ghostex_gx_chat_core::transcript::open_questions::Asker],
    cli_withdrawn: &HashMap<String, i64>,
) {
    if cli_withdrawn.is_empty() {
        return;
    }
    for asker in askers.iter_mut() {
        if asker.answered || asker.tags.is_empty() {
            continue;
        }
        let mut added = false;
        for tag in &asker.tags {
            let upper = tag.to_ascii_uppercase();
            let withdrawn = cli_withdrawn
                .get(&upper)
                .is_some_and(|&w| asker.at.is_none_or(|a| w >= a));
            if !withdrawn {
                continue;
            }
            if !asker
                .withdrawn
                .iter()
                .any(|known| known.eq_ignore_ascii_case(tag))
            {
                asker.withdrawn.push(tag.clone());
                added = true;
            }
            if !asker
                .superseded
                .iter()
                .any(|known| known.eq_ignore_ascii_case(tag))
            {
                asker.superseded.push(tag.clone());
                added = true;
            }
        }
        if added && asker.superseded.len() >= asker.tags.len() {
            asker.obsolete = true;
        }
    }
}
