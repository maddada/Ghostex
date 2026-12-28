//! Answering a Live page search: the pages that hold every typed word (or a related one), the
//! filters, and the order.

use std::collections::HashMap;

use rusqlite::{params_from_iter, types::Value as SqlValue, Connection};
use serde_json::{json, Map, Value};

use ghostex_gx_core::text_search::{folded_terms, is_unspaced, word_start_highlights, Folded};
use ghostex_gx_protocol::session_ref::parse_global_session_ref;
use ghostex_settings_catalog::search::within_one_edit;

use super::store::{between_scripts, VIDEO_MARK};
use super::words::{sought, Sought};

const DEFAULT_LIMIT: usize = 30;
const MAX_LIMIT: usize = 100;
/// A word that fewer pages than this hold may be typed wrong.
const RARE: i64 = 3;
/// The word it may stand for is on at least this many pages.
const COMMON: i64 = 8;
/// Shorter words have too many neighbours one letter away.
const TYPO_MIN_CHARS: usize = 4;
const SNIPPET_LEAD: usize = 40;
const SNIPPET_CHARS: usize = 200;

/// How much a word counts by where it is: a page named after it is worth more than one that says it.
const IN_TITLE: f64 = 10.0;
/// A related word in the title.
const RELATED_IN_TITLE: f64 = 9.0;
/// The typed word is in the title, but starts no word there: "hub" in GitHub.
const INSIDE_TITLE: f64 = 5.0;
const IN_HEADS: f64 = 4.0;
const IN_ANSWERS: f64 = 3.0;
const IN_BODY: f64 = 1.0;
/// "video" was typed and the page holds one.
const HOLDS_VIDEO: f64 = 3.0;
/// A page made now is worth this much more; a week later a third of it.
const FRESH: f64 = 5.0;
const FRESH_DAYS: f64 = 7.0;

pub(super) struct Query {
    text: String,
    project_id: Option<String>,
    answered: Option<bool>,
    starred: Option<bool>,
    video: Option<bool>,
    limit: usize,
    offset: usize,
}

impl Query {
    pub(super) fn from_params(params: &Map<String, Value>) -> Self {
        let text = |key: &str| {
            (params.get(key).and_then(Value::as_str))
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let choice = |key: &str| match params.get(key) {
            Some(Value::Bool(value)) => Some(*value),
            Some(Value::String(value)) if value == "yes" => Some(true),
            Some(Value::String(value)) if value == "no" => Some(false),
            _ => None,
        };
        let count = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_u64)
                .map(|value| value as usize)
        };
        Self {
            text: text("query").unwrap_or_default(),
            project_id: text("projectId"),
            answered: choice("answered"),
            starred: choice("starred"),
            video: choice("video"),
            limit: count("limit").map_or(DEFAULT_LIMIT, |limit| limit.clamp(1, MAX_LIMIT)),
            offset: count("offset").unwrap_or(0),
        }
    }
}

struct Found {
    rowid: i64,
    id: String,
    title: String,
    created_at: String,
    session_ref: String,
    project_id: String,
    asks: bool,
    answered: bool,
    video: bool,
    score: f64,
}

pub(super) fn search(
    index: &Connection,
    domain: &Connection,
    names: &HashMap<String, String>,
    query: &Query,
) -> rusqlite::Result<Value> {
    // One state of the index for the whole answer: its pages are written anew at any time.
    let read = index.unchecked_transaction()?;
    let index: &Connection = &read;
    let terms = folded_terms(&query.text);
    let mut corrected = Map::new();
    let mut wanted: Vec<Sought> = Vec::with_capacity(terms.len());
    for term in &terms {
        let mut seek = sought(term);
        if let Some(meant) = meant(index, &seek)? {
            corrected.insert(term.clone(), json!(meant));
            let typed = std::mem::replace(&mut seek, sought(&meant));
            seek.words.extend(typed.words);
        }
        wanted.push(seek);
    }
    let mut found = matching(index, &wanted, &terms)?;
    for page in &mut found {
        // The chat may have moved to another project since the page was read.
        if let Some(moved) = crate::no_project::moved_refs::followed_ref(&page.session_ref) {
            page.session_ref = moved;
        }
        page.project_id = parse_global_session_ref(&page.session_ref)
            .map_or_else(String::new, |parts| parts.project_id.to_string());
    }
    found.sort_by(|a, b| {
        (b.score.total_cmp(&a.score)).then_with(|| b.created_at.cmp(&a.created_at))
    });
    let starred = crate::session_chat_open_questions::starred_pages_of_all_chats(domain);
    found.retain(|page| {
        // "Not answered" is a page that asks something, not one with nothing to answer.
        (query.answered).is_none_or(|yes| {
            if yes {
                page.answered
            } else {
                page.asks && !page.answered
            }
        }) && (query.starred).is_none_or(|yes| starred.contains(&page.id) == yes)
            && (query.video).is_none_or(|yes| page.video == yes)
    });
    // The same page published twice in one chat, without saying that it replaces the first.
    let mut seen: HashMap<(String, String), String> = HashMap::new();
    for page in &found {
        let newest = seen
            .entry((page.session_ref.clone(), page.title.clone()))
            .or_default();
        if page.created_at > *newest {
            newest.clone_from(&page.created_at);
        }
    }
    found.retain(|page| {
        seen.get(&(page.session_ref.clone(), page.title.clone())) == Some(&page.created_at)
    });
    let mut projects: HashMap<&str, usize> = HashMap::new();
    for page in &found {
        *projects.entry(&page.project_id).or_default() += 1;
    }
    let mut projects: Vec<(&str, &str, usize)> = projects
        .into_iter()
        .filter_map(|(id, count)| Some((id, names.get(id)?.as_str(), count)))
        .collect();
    projects.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(b.1)));
    let projects: Vec<Value> = projects
        .into_iter()
        .map(|(id, name, count)| json!({ "id": id, "name": name, "count": count }))
        .collect();
    if let Some(project_id) = &query.project_id {
        found.retain(|page| page.project_id == *project_id);
    }
    let marked: Vec<String> = wanted.into_iter().flat_map(|seek| seek.words).collect();
    let total = found.len();
    let pages = found
        .into_iter()
        .skip(query.offset)
        .take(query.limit)
        .map(|page| {
            let mut row = json!({
                "id": page.id,
                "title": page.title,
                "createdAt": page.created_at,
                "sessionRef": page.session_ref,
                "projectId": page.project_id,
                "project": names.get(&page.project_id),
                "answered": page.answered,
                "waiting": page.asks && !page.answered,
                "starred": starred.contains(&page.id),
                "video": page.video,
                "score": page.score,
            });
            if !marked.is_empty() && !holds_any(&Folded::new(&page.title).text, &marked) {
                if let Some((from, text)) = snippet(index, page.rowid, &marked)? {
                    row["from"] = json!(from);
                    row["highlights"] = json!(word_start_highlights(&text, &marked));
                    row["snippet"] = json!(text);
                }
            }
            Ok(row)
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({
        "pages": pages,
        "total": total,
        "projects": projects,
        "terms": marked,
        "corrected": corrected,
    }))
}

/// Pages that hold every word, scored; every page when there is none.
fn matching(
    index: &Connection,
    wanted: &[Sought],
    terms: &[String],
) -> rusqlite::Result<Vec<Found>> {
    const COLUMNS: &str = "p.rowid, p.id, p.title, p.createdAt, p.sessionRef, p.asks, p.answered,
        p.video, p.foldedTitle, p.heads, p.answers";
    let mut sql = format!("SELECT {COLUMNS} FROM pages p WHERE p.shown");
    let mut args: Vec<SqlValue> = Vec::new();
    for (seek, term) in wanted.iter().zip(terms) {
        let Some(matching) = any_of(seek) else {
            continue;
        };
        // A title also holds the word inside another one, as everything found by its name does.
        sql.push_str(&format!(
            " AND p.rowid IN (SELECT rowid FROM pages_fts WHERE pages_fts MATCH ?{}
               UNION SELECT rowid FROM pages WHERE shown = 1 AND instr(foldedTitle, ?{}))",
            args.len() + 1,
            args.len() + 2
        ));
        args.push(SqlValue::Text(matching));
        args.push(SqlValue::Text(term.clone()));
    }
    if args.is_empty() && !wanted.is_empty() {
        return Ok(Vec::new());
    }
    let now = chrono::Utc::now();
    let mut statement = index.prepare_cached(&sql)?;
    let mut rows = statement.query(params_from_iter(args))?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let mut page = Found {
            rowid: row.get(0)?,
            id: row.get(1)?,
            title: row.get(2)?,
            created_at: row.get(3)?,
            session_ref: row.get(4)?,
            project_id: String::new(),
            asks: row.get(5)?,
            answered: row.get(6)?,
            video: row.get(7)?,
            score: 0.0,
        };
        if !wanted.is_empty() {
            let title: String = row.get(8)?;
            let heads = Folded::new(row.get_ref(9)?.as_str().unwrap_or_default()).text;
            let answers = Folded::new(row.get_ref(10)?.as_str().unwrap_or_default()).text;
            let elsewhere = [&title, &heads, &answers];
            if !holds_split_words(index, page.rowid, wanted, &elsewhere)? {
                continue;
            }
            let score: f64 = (wanted.iter().zip(terms))
                .map(|(seek, term)| {
                    let place = if starts_a_word(&title, &seek.words[0]) {
                        IN_TITLE
                    } else if holds_any(&title, &seek.words) {
                        RELATED_IN_TITLE
                    } else if title.contains(term.as_str()) {
                        INSIDE_TITLE
                    } else if holds_any(&heads, &seek.words) {
                        IN_HEADS
                    } else if holds_any(&answers, &seek.words) {
                        IN_ANSWERS
                    } else {
                        IN_BODY
                    };
                    place
                        + if seek.video && page.video {
                            HOLDS_VIDEO
                        } else {
                            0.0
                        }
                })
                .sum();
            page.score = score / wanted.len() as f64 + fresh(&page.created_at, now);
        }
        found.push(page);
    }
    Ok(found)
}

/// Whether the page really holds the words of two scripts ("12月"): the index finds their parts
/// anywhere on it (`starts_with`).
fn holds_split_words(
    index: &Connection,
    rowid: i64,
    wanted: &[Sought],
    elsewhere: &[&String],
) -> rusqlite::Result<bool> {
    let missing: Vec<&Sought> = (wanted.iter())
        .filter(|seek| {
            let words = &seek.words;
            words
                .iter()
                .all(|word| between_scripts(word, ' ') != word.as_str())
                && !(words.iter()).any(|word| elsewhere.iter().any(|text| text.contains(word)))
        })
        .collect();
    if missing.is_empty() {
        return Ok(true);
    }
    let body: String = index
        .prepare_cached("SELECT body FROM pages WHERE rowid = ?1")?
        .query_row([rowid], |row| row.get(0))?;
    let body = Folded::new(&body).text;
    Ok((missing.iter()).all(|seek| seek.words.iter().any(|word| body.contains(word))))
}

fn fresh(created_at: &str, now: chrono::DateTime<chrono::Utc>) -> f64 {
    chrono::DateTime::parse_from_rfc3339(created_at).map_or(0.0, |at| {
        let seconds = now.signed_duration_since(at).num_seconds().max(0) as f64;
        FRESH * (-seconds / 86_400.0 / FRESH_DAYS).exp()
    })
}

/// The FTS5 query for a page with any of the words, or a video when that is what was typed. `None`
/// for a word without a letter or digit.
fn any_of(seek: &Sought) -> Option<String> {
    let mut words: Vec<String> = (seek.words.iter())
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .map(|word| starts_with(word))
        .collect();
    if seek.video {
        words.push(VIDEO_MARK.to_string());
    }
    (!words.is_empty()).then(|| format!("({})", words.join(" OR ")))
}

fn starts_with(word: &str) -> String {
    // Not at a space: words typed in quotes stay together.
    let parts: Vec<String> = between_scripts(word, '\u{1f}')
        .split('\u{1f}')
        .map(part_starts_with)
        .collect();
    format!("({})", parts.join(" AND "))
}

fn part_starts_with(word: &str) -> String {
    let letters: Vec<char> = word.chars().collect();
    if letters.len() > 2 && letters.iter().all(|c| is_unspaced(*c)) {
        // The index holds a run of Chinese, Japanese or Korean as its pairs of letters, one after
        // the other (`short_words`), so a longer word is found anywhere in the run by its own.
        let pairs: Vec<String> = letters
            .windows(2)
            .map(|pair| pair.iter().collect())
            .collect();
        return format!("\"{}\"", pairs.join(" "));
    }
    format!("\"{}\"*", word.replace('"', "\"\""))
}

/// The word that was meant when hardly any page has the typed one and many have one a letter away.
fn meant(index: &Connection, seek: &Sought) -> rusqlite::Result<Option<String>> {
    let [typed] = seek.words.as_slice() else {
        return Ok(None);
    };
    let letters: Vec<char> = typed.chars().collect();
    if letters.len() < TYPO_MIN_CHARS || !letters.iter().all(|c| c.is_alphabetic()) {
        return Ok(None);
    }
    let held: i64 = index
        .prepare_cached(
            "SELECT count(*) FROM (SELECT rowid FROM pages_fts WHERE pages_fts MATCH ?1 LIMIT ?2)",
        )?
        .query_row(rusqlite::params![starts_with(typed), RARE], |row| {
            row.get(0)
        })?;
    if held >= RARE {
        return Ok(None);
    }
    // Or it is a part of longer names: "base" of "database".
    let named: i64 = index
        .prepare_cached("SELECT count(*) FROM pages WHERE shown = 1 AND instr(foldedTitle, ?1)")?
        .query_row([typed], |row| row.get(0))?;
    if named >= RARE {
        return Ok(None);
    }
    // A first letter is hardly ever the wrong one, and the words are read in its order.
    let first = letters[0].to_string();
    let after = format!("{first}\u{10ffff}");
    let mut statement = index.prepare_cached(
        "SELECT term, doc FROM pages_words WHERE term >= ?1 AND term < ?2 AND doc >= ?3",
    )?;
    let mut rows = statement.query(rusqlite::params![first, after, COMMON])?;
    let mut best: Option<(i64, String)> = None;
    while let Some(row) = rows.next()? {
        let word: String = row.get(0)?;
        let pages: i64 = row.get(1)?;
        if best.as_ref().is_some_and(|(most, _)| *most >= pages) {
            continue;
        }
        if within_one_edit(&letters, &word.chars().collect::<Vec<_>>()) {
            best = Some((pages, word));
        }
    }
    Ok(best.map(|(_, word)| word))
}

fn starts_a_word(folded: &str, word: &str) -> bool {
    word_start(folded, word).is_some()
}

fn holds_any(folded: &str, words: &[String]) -> bool {
    words.iter().any(|word| starts_a_word(folded, word))
}

fn word_start(folded: &str, word: &str) -> Option<usize> {
    folded.match_indices(word).map(|(at, _)| at).find(|at| {
        // A word written without spaces between words starts anywhere.
        word.starts_with(is_unspaced)
            || !(folded[..*at].chars().next_back())
                .is_some_and(|before| before.is_alphanumeric() && !is_unspaced(before))
    })
}

/// One line of the page around the first word found: the user's own answers before the page's text.
fn snippet(
    index: &Connection,
    rowid: i64,
    words: &[String],
) -> rusqlite::Result<Option<(&'static str, String)>> {
    let (heads, answers, body): (String, String, String) = index
        .prepare_cached("SELECT heads, answers, body FROM pages WHERE rowid = ?1")?
        .query_row([rowid], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok([("answers", answers), ("page", heads), ("page", body)]
        .into_iter()
        .find_map(|(from, text)| {
            let folded = Folded::new(&text);
            let at = (words.iter())
                .filter_map(|word| word_start(&folded.text, word))
                .min()?;
            Some((from, around(&text, folded.origin(at))))
        }))
}

fn around(text: &str, at: usize) -> String {
    let mut start = text.floor_char_boundary(at.saturating_sub(SNIPPET_LEAD));
    if start > 0 {
        start += text[start..at]
            .find(char::is_whitespace)
            .unwrap_or(at - start);
    }
    // An answer of its own starts the line.
    start += text[start..at].rfind('\n').unwrap_or(0);
    let end = text.floor_char_boundary(start + SNIPPET_CHARS * 4);
    let line = text[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut shown: String = line.chars().take(SNIPPET_CHARS).collect();
    let cut = shown.len() < line.len() || end < text.len();
    if start > 0 {
        shown.insert(0, '…');
    }
    if cut {
        shown.push('…');
    }
    shown
}

pub(super) fn project_names(domain: &Connection) -> rusqlite::Result<HashMap<String, String>> {
    domain
        .prepare_cached("SELECT projectId, name FROM projects")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}
