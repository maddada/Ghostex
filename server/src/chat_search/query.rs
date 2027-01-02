//! Answering a search: the newest matching messages from the index, one result per chat, ranked
//! by how well the message matches and then by how recent it is, each with a snippet around the
//! match.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, OptionalExtension};
use serde_json::{json, Value};

use ghostex_gx_core::text_search::{
    fold_into, folded_terms, highlights, is_unspaced, Folded, Scorer, INSIDE_A_WORD, STARTS_A_WORD,
};

pub(super) const DEFAULT_LIMIT: usize = 20;
pub(super) const MAX_LIMIT: usize = 50;
/// At most this many of a word's trigrams go to the index (spread over the word, first and last
/// included); the text check after it makes up for the ones left out.
const TRIGRAMS_PER_WORD: usize = 8;
/// The newest matching messages read per query. A common word stops here instead of reading every
/// message, so the time stays flat as history grows.
const HIT_LIMIT: i64 = 4_000;
/// Reading stops once this many chats hold the words as well as any can (or as well as anything
/// left to read): older chats only add more of the same, and the results show fifty at most.
const ENOUGH_CHATS: usize = 200;
const SNIPPET_CHARS: usize = 240;
/// Results show one line, so the match sits near the start of the snippet.
const SNIPPET_LEAD: usize = 24;

pub(super) struct Query {
    pub text: String,
    pub project_id: Option<String>,
    pub limit: usize,
    /// Read chats from outside Ghostex is on: conversations imported from outside Ghostex may be
    /// results (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs).
    pub outside_chats: bool,
    /// The sessions left out, so their messages are never read: a coordinator's workers hold most
    /// of the words of whoever works with one, and used up `HIT_LIMIT` before the user's own chats
    /// were reached. Empty for `ghostex sessions search`.
    pub left_out: Arc<HashSet<(String, String)>>,
}

struct Group {
    transcript_id: i64,
    /// The message that matches best (the newest of equals): the snippet comes from it.
    best_rowid: i64,
    best_quality: f64,
    latest_at: i64,
    hits: usize,
}

pub(super) fn search(index: &Connection, domain: &Connection, query: &Query) -> Vec<Value> {
    let terms = folded_terms(&query.text);
    // One letter is no word yet, except where one letter can be a word.
    let letters = || terms.iter().flat_map(|term| term.chars());
    if letters().count() < 2 && !letters().any(is_unspaced) {
        return Vec::new();
    }
    let Ok(left_out) = transcripts_left_out(index, &query.left_out) else {
        return Vec::new();
    };
    let groups = match hit_groups(index, &terms, query.project_id.as_deref(), &left_out) {
        Ok(groups) => groups,
        Err(_) => return Vec::new(),
    };
    let mut ranked: Vec<Value> = Vec::new();
    for group in groups {
        if ranked.len() >= query.limit {
            break;
        }
        let Some(session) = shown_session(index, domain, group.transcript_id, query) else {
            continue;
        };
        let Ok(Some((message_id, role, at_ms, text))) = index
            .query_row(
                "SELECT messageId, role, atMs, text FROM messages WHERE rowid = ?1",
                [group.best_rowid],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
        else {
            continue;
        };
        let folded = Folded::new(&text);
        let (quality, at) = Scorer::new(&terms)
            .score(&folded.text)
            .map_or((group.best_quality, None), |(quality, at)| {
                (quality, Some(folded.origin(at)))
            });
        let mut row = session;
        row["source"] = json!(if role == 0 { "user" } else { "assistant" });
        let shown = snippet(&text, at);
        row["highlights"] = json!(highlights(&shown, &terms));
        row["snippet"] = json!(shown);
        row["messageId"] = json!(message_id);
        row["messageAtMs"] = if at_ms > 0 { json!(at_ms) } else { Value::Null };
        row["hits"] = json!(group.hits);
        row["quality"] = json!(quality);
        ranked.push(row);
    }
    ranked
}

/// The FTS5 query for the messages that may hold every term, and the index that answers it. `None`
/// when no term has a letter or digit.
///
/// The indexes keep no positions (`detail=none`, a third of the size), so they cannot match a
/// phrase: `messages_fts` finds the messages holding each word's trigrams and `short_fts` those
/// with a word that starts like a one or two letter word; the check in `hit_groups` keeps those
/// that hold the words themselves. Next to a longer word a short one is only checked in the text:
/// asking both indexes at once reads every message with the short word, which is most of them.
fn index_query(terms: &[String]) -> Option<(&'static str, String)> {
    let quoted = |text: &str| format!("\"{}\"", text.replace('"', "\"\""));
    let trigrams: Vec<String> = terms
        .iter()
        .flat_map(|term| word_trigrams(term))
        .map(|trigram| quoted(&trigram))
        .collect();
    if !trigrams.is_empty() {
        return Some(("messages_fts", trigrams.join(" ")));
    }
    let short: Vec<String> = terms
        .iter()
        .filter(|term| term.chars().any(char::is_alphanumeric))
        .map(|term| {
            // Two letters of an unspaced script are stored as a word of their own (`short_words`),
            // which the prefix finds like the start of any other word.
            format!("{}*", quoted(term))
        })
        .collect();
    (!short.is_empty()).then(|| ("short_fts", short.join(" ")))
}

/// What to ask the indexes, best first, each with the best quality its messages can have (`None` as
/// good as any). A lone word of two or three letters matches a large part of all messages, and
/// reading each one's text to tell the word itself from the start of another took seconds on a
/// busy computer. `short_fts` knows: messages with that very word, then with one that starts so,
/// then the ones that only hold the letters.
fn passes(terms: &[String]) -> Vec<(&'static str, String, Option<f64>)> {
    if let [term] = terms {
        if matches!(term.len(), 2 | 3) && term.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            let mut passes = vec![
                ("short_fts", format!("\"{term}\""), None),
                ("short_fts", format!("\"{term}\"*"), Some(STARTS_A_WORD)),
            ];
            if term.len() == 3 {
                passes.push(("messages_fts", format!("\"{term}\""), Some(INSIDE_A_WORD)));
            }
            return passes;
        }
    }
    index_query(terms)
        .map(|(table, matching)| (table, matching, None))
        .into_iter()
        .collect()
}

/// The transcripts only left out sessions read, as a JSON list.
fn transcripts_left_out(
    index: &Connection,
    sessions: &HashSet<(String, String)>,
) -> rusqlite::Result<String> {
    let mut read_by_others: HashMap<i64, bool> = HashMap::new();
    if !sessions.is_empty() {
        let mut statement = index.prepare_cached(
            "SELECT transcriptId, projectId, sessionId FROM sessions WHERE transcriptId IS NOT NULL",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            *read_by_others.entry(row.get(0)?).or_default() |=
                !sessions.contains(&(row.get(1)?, row.get(2)?));
        }
    }
    let left_out: Vec<i64> = read_by_others
        .into_iter()
        .filter_map(|(transcript, others)| (!others).then_some(transcript))
        .collect();
    Ok(json!(left_out).to_string())
}

/// The newest hits, grouped by transcript, best match first (each chat by its best message), then
/// newest. Every hit is scored as it is checked, so an older chat that holds the whole word ranks
/// above newer ones that hold it only inside other words.
fn hit_groups(
    index: &Connection,
    terms: &[String],
    project_id: Option<&str>,
    left_out: &str,
) -> rusqlite::Result<Vec<Group>> {
    let in_project = if project_id.is_some() {
        "AND m.transcriptId IN (SELECT transcriptId FROM sessions WHERE projectId = ?4)"
    } else {
        ""
    };
    let scorer = Scorer::new(terms);
    let mut groups: Vec<Group> = Vec::new();
    let mut by_transcript: HashMap<i64, usize> = HashMap::new();
    let mut folded = String::new();
    // The text is read on its own, and only when it can still change something: most messages with
    // a common word are of chats already known to hold it.
    let mut text = index.prepare_cached("SELECT text FROM messages WHERE rowid = ?1")?;
    // An index from before the short words (14.2) is searched as it was until it is made again.
    let short_words = index
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE name = 'short_fts'")?
        .exists([])?;
    let passes = if short_words {
        passes(terms)
    } else {
        (index_query(terms).into_iter())
            .map(|(table, matching)| (table, matching, None))
            .collect()
    };
    // The messages counted by an earlier pass; a later one lists them again.
    let mut counted: HashSet<i64> = HashSet::new();
    for (table, matching, best) in &passes {
        let best = best.unwrap_or(scorer.perfect);
        let mut enough = groups
            .iter()
            .filter(|group| group.best_quality >= best)
            .count();
        if enough >= ENOUGH_CHATS {
            break;
        }
        let mut args = vec![
            SqlValue::Text(matching.clone()),
            SqlValue::Integer(HIT_LIMIT),
            SqlValue::Text(left_out.to_string()),
        ];
        args.extend(project_id.map(|id| SqlValue::Text(id.to_string())));
        // Rows are numbered by the time of their message (store.rs), so this reads the newest first.
        let mut statement = index.prepare_cached(&format!(
            "SELECT m.rowid, m.transcriptId, m.atMs FROM {table} f
             JOIN messages m ON m.rowid = f.rowid
             WHERE {table} MATCH ?1 {in_project}
               AND m.transcriptId NOT IN (SELECT value FROM json_each(?3))
             ORDER BY f.rowid DESC LIMIT ?2"
        ))?;
        let mut rows = statement.query(params_from_iter(args))?;
        while let Some(row) = rows.next()? {
            let rowid: i64 = row.get(0)?;
            let transcript_id: i64 = row.get(1)?;
            if passes.len() > 1 && !counted.insert(rowid) {
                continue;
            }
            let known = by_transcript.get(&transcript_id).copied();
            if let Some(group) = known.map(|at| &mut groups[at]) {
                if group.best_quality >= best {
                    group.hits += 1;
                    group.latest_at = group.latest_at.max(row.get(2)?);
                    continue;
                }
            }
            let held = text.query_row([rowid], |row| {
                fold_into(row.get_ref(0)?.as_str().unwrap_or_default(), &mut folded);
                Ok(())
            });
            if held.optional()?.is_none() {
                continue;
            }
            let Some((quality, _)) = scorer.score(&folded) else {
                continue;
            };
            let at = known.unwrap_or_else(|| {
                by_transcript.insert(transcript_id, groups.len());
                groups.push(Group {
                    transcript_id,
                    best_rowid: rowid,
                    best_quality: 0.0,
                    latest_at: 0,
                    hits: 0,
                });
                groups.len() - 1
            });
            let group = &mut groups[at];
            group.hits += 1;
            group.latest_at = group.latest_at.max(row.get(2)?);
            // Hits arrive newest first, so a later one replaces the best only when better.
            if quality > group.best_quality {
                let before = group.best_quality;
                group.best_quality = quality;
                group.best_rowid = rowid;
                if before < best && quality >= best {
                    enough += 1;
                    if enough >= ENOUGH_CHATS {
                        break;
                    }
                }
            }
        }
    }
    groups.sort_by(|a, b| {
        b.best_quality
            .total_cmp(&a.best_quality)
            .then(b.latest_at.cmp(&a.latest_at))
    });
    Ok(groups)
}

/// Whether the session exists and may be shown: one from outside Ghostex only while those chats
/// are read (`Query::outside_chats`).
pub(super) fn session_is_shown(
    domain: &Connection,
    project_id: &str,
    session_id: &str,
    outside_chats: bool,
) -> bool {
    if crate::session_delete::is_deleted(project_id, session_id) {
        return false;
    }
    domain
        .prepare_cached(
            "SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2
               AND (?3 OR json_type(runtimeSettingsJson, '$.externalSession') IS NOT 'true')",
        )
        .and_then(|mut statement| {
            statement.exists(rusqlite::params![project_id, session_id, outside_chats])
        })
        .unwrap_or(false)
}

/// The session a transcript's result opens: the most recently updated session that reads it and
/// still exists (a session deleted since the last sweep is left out), in the asked project.
fn shown_session(
    index: &Connection,
    domain: &Connection,
    transcript_id: i64,
    query: &Query,
) -> Option<Value> {
    let mut statement = index
        .prepare_cached(
            "SELECT projectId, sessionId FROM sessions WHERE transcriptId = ?1
             ORDER BY updatedAt DESC",
        )
        .ok()?;
    let candidates: Vec<(String, String)> = statement
        .query_map([transcript_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .ok()?
        .flatten()
        .collect();
    let mut lookup = domain
        .prepare_cached(
            "SELECT title, lifecycleState, agentId, updatedAt, runtimeSettingsJson FROM sessions
             WHERE projectId = ?1 AND sessionId = ?2
               AND (?3 OR json_type(runtimeSettingsJson, '$.externalSession') IS NOT 'true')",
        )
        .ok()?;
    for (project_id, session_id) in candidates {
        if query
            .project_id
            .as_deref()
            .is_some_and(|wanted| wanted != project_id)
        {
            continue;
        }
        let key = (project_id, session_id);
        if query.left_out.contains(&key) || crate::session_delete::is_deleted(&key.0, &key.1) {
            continue;
        }
        let (project_id, session_id) = key;
        let found = lookup
            .query_row(
                rusqlite::params![&project_id, &session_id, query.outside_chats],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten();
        if let Some((title, lifecycle, agent_id, updated_at, runtime)) = found {
            // A chat still without a name goes by the words it started on, as in the sidebar.
            let runtime: Value = serde_json::from_str(&runtime).unwrap_or_default();
            let shown = crate::presentation::project_session_title(
                &json!({ "title": title, "agentId": agent_id, "runtimeSettings": runtime }),
            );
            let title = match shown.get("titleSource").and_then(Value::as_str) {
                Some("draft") => shown["displayTitle"].clone(),
                _ => json!(title),
            };
            return Some(json!({
                "projectId": project_id,
                "sessionId": session_id,
                "title": title,
                "lifecycleState": lifecycle,
                "agentId": agent_id,
                "updatedAt": updated_at,
            }));
        }
    }
    None
}

/// The trigrams of a word the index is asked for: all of a short word's, an even spread of a long
/// one's.
fn word_trigrams(term: &str) -> Vec<String> {
    let chars: Vec<char> = term.chars().collect();
    let all: Vec<String> = chars
        .windows(3)
        .map(|window| window.iter().collect::<String>())
        .collect();
    let mut picked: Vec<String> = Vec::new();
    let count = all.len();
    let wanted = count.min(TRIGRAMS_PER_WORD);
    for step in 0..wanted {
        let at = if wanted == 1 {
            0
        } else {
            step * (count - 1) / (wanted - 1)
        };
        if !picked.contains(&all[at]) {
            picked.push(all[at].clone());
        }
    }
    picked
}

/// Up to 240 characters starting a few words before the match at `at`, whitespace collapsed and
/// emphasis and code marks dropped, with ellipses where the text was cut.
fn snippet(text: &str, at: Option<usize>) -> String {
    let at = at.unwrap_or(0).min(text.len());
    let mut start = at.saturating_sub(SNIPPET_LEAD);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    if start > 0 {
        if let Some((space, ch)) = text[start..at]
            .char_indices()
            .find(|(_, c)| c.is_whitespace())
        {
            start += space + ch.len_utf8();
        }
    }
    let mut raw_end = (start + SNIPPET_CHARS * 4).min(text.len());
    while !text.is_char_boundary(raw_end) {
        raw_end += 1;
    }
    let shown = text[start..raw_end]
        .replace("**", "")
        .replace('`', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = shown.chars().take(SNIPPET_CHARS - 2).collect();
    let cut = out.len() < shown.len() || raw_end < text.len();
    if start > 0 {
        out.insert(0, '…');
    }
    if cut {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod snippet_tests {
    use super::snippet;

    fn check(sep: &str) {
        let text = format!(
            "{}{sep}word{sep}{}needle tail",
            "x".repeat(10),
            "y".repeat(20)
        );
        let at = text.find("needle").unwrap();
        let out = snippet(&text, Some(at));
        assert!(out.contains("needle"), "{out}");
    }

    #[test]
    fn snippet_handles_multibyte_whitespace_and_emoji() {
        check("\u{00A0}");
        check("\u{3000}");
        check(" 😀 ");
        check("😀\u{3000}");
        let text = format!("{}\u{3000}needle", "😀".repeat(12));
        snippet(&text, text.find("needle"));
    }
}
