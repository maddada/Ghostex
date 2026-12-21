use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::agent::Agent;

use super::*;

/// How far apart, in seconds, a history line and the first transcript step of the conversation it
/// opened may be stamped.
const FIRST_PROMPT_MATCH_SECONDS: i64 = 5;

impl Scanner {
    // -----------------------------------------------------------------------
    // antigravity (agy)
    // -----------------------------------------------------------------------

    /// CDXC:PromptSearch 2026-10-17 WHY:
    /// agy keeps its conversations encrypted, so its prompt log (`history.jsonl`) is the source. A
    /// conversation's first prompt is logged before agy has a conversation id, so that line is tied
    /// to its conversation through the first step of the plain transcript agy writes under
    /// `brain/<id>/.system_generated/logs/` (same text, same second); without it the opening prompt
    /// of every conversation could not resume. Titles and last-active times come from agy's
    /// `conversation_summaries.db`.
    pub(super) fn scan_antigravity(&mut self) {
        let root = self.path(".gemini/antigravity-cli");
        let Some(data) = read_all(&root.join("history.jsonl")) else {
            return;
        };
        let summaries = read_antigravity_summaries(&root.join("conversation_summaries.db"));
        self.parse_antigravity_history_lazy(&data, &summaries, Some(&root.join("brain")));
    }

    pub fn parse_antigravity_history(
        &mut self,
        data: &[u8],
        summaries: &HashMap<String, AntigravitySummary>,
        first_prompts: &[AntigravityFirstPrompt],
    ) {
        let record_start = self.records.len();
        self.push_antigravity_history_raw(data);
        let by_text = index_first_prompts(first_prompts);
        self.finalize_antigravity_records(record_start, summaries, &by_text);
    }

    fn parse_antigravity_history_lazy(
        &mut self,
        data: &[u8],
        summaries: &HashMap<String, AntigravitySummary>,
        brain_dir: Option<&Path>,
    ) {
        let record_start = self.records.len();
        self.push_antigravity_history_raw(data);
        let needs_first_prompts = self.records[record_start..]
            .iter()
            .any(|rec| rec.session.is_empty());
        let first_prompts = if needs_first_prompts {
            brain_dir
                .map(|dir| self.read_antigravity_first_prompts_cached(dir))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let by_text = index_first_prompts(&first_prompts);
        self.finalize_antigravity_records(record_start, summaries, &by_text);
    }

    fn push_antigravity_history_raw(&mut self, data: &[u8]) {
        for line in data.split(|&b| b == b'\n') {
            if line.is_empty() {
                continue;
            }
            let Some(v) = parse_line(line) else { continue };
            if string_field(&v, "type").is_some_and(|kind| !kind.is_empty()) {
                // `slash_command` lines are commands, not prompts.
                continue;
            }
            let Some(display) = string_field(&v, "display") else {
                continue;
            };
            let Some(text) = visible_user_prompt(display) else {
                continue;
            };
            let ts = timestamp_value(field(&v, "timestamp"));
            let session = string_field(&v, "conversationId")
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .unwrap_or_default();
            self.records.push(Record {
                agent: Agent::Antigravity,
                kind: RecordKind::User,
                interrupted: false,
                title: String::new(),
                text,
                project: string_field(&v, "workspace").unwrap_or("").to_string(),
                session,
                ts,
                meta: Meta {
                    provider: "google".to_string(),
                    ..Default::default()
                },
            });
        }
    }

    fn finalize_antigravity_records(
        &mut self,
        record_start: usize,
        summaries: &HashMap<String, AntigravitySummary>,
        by_text: &HashMap<&str, Vec<&AntigravityFirstPrompt>>,
    ) {
        let mut last_active: HashMap<String, i64> = HashMap::new();
        for rec in &mut self.records[record_start..] {
            if rec.session.is_empty() {
                if let Some(candidates) = by_text.get(rec.text.as_str()) {
                    if let Some(first) = candidates
                        .iter()
                        .find(|first| (first.ts - rec.ts).abs() <= FIRST_PROMPT_MATCH_SECONDS)
                    {
                        rec.session = first.session.clone();
                    }
                }
            }
            if !rec.session.is_empty() {
                let latest = last_active.entry(rec.session.clone()).or_insert(rec.ts);
                *latest = (*latest).max(rec.ts);
            }
        }
        for rec in &mut self.records[record_start..] {
            if rec.session.is_empty() {
                continue;
            }
            let summary = summaries.get(&rec.session);
            if let Some(summary) = summary {
                rec.title = summary.title.clone();
            }
            let ts = summary
                .map(|summary| summary.ts)
                .filter(|ts| *ts > 0)
                .or_else(|| last_active.get(&rec.session).copied());
            if let Some(ts) = ts {
                rec.ts = ts;
            }
        }
    }
    fn read_antigravity_first_prompts_cached(
        &mut self,
        brain: &Path,
    ) -> Vec<AntigravityFirstPrompt> {
        let dirs = read_dir_sorted(brain);
        let mut out = Vec::new();
        let mut misses: Vec<(PathBuf, String, u64, i64)> = Vec::new();
        for dir in &dirs {
            let transcript = dir.join(".system_generated/logs/transcript.jsonl");
            let Ok(stat) = std::fs::metadata(&transcript) else {
                continue;
            };
            self.file_cache.mark_live(&transcript);
            let key = transcript.to_string_lossy().into_owned();
            if let Some((size, mtime_ns)) = super::file_cache::stat_stamp(&stat) {
                if let Some(raw) = self.file_cache.get_raw(&key, size, mtime_ns) {
                    if !raw.is_empty() {
                        if let Ok(fp) = serde_json::from_str::<AntigravityFirstPrompt>(raw) {
                            out.push(fp);
                        }
                    }
                    continue;
                }
                misses.push((dir.clone(), key, size, mtime_ns));
            } else if let Some(fp) = read_antigravity_first_prompt_in_dir(dir) {
                out.push(fp);
            }
        }

        if !misses.is_empty() {
            let parsed: Vec<(String, u64, i64, Option<AntigravityFirstPrompt>)> =
                if misses.len() < 16 {
                    misses
                        .into_iter()
                        .map(|(dir, key, size, mtime_ns)| {
                            let fp = read_antigravity_first_prompt_in_dir(&dir);
                            (key, size, mtime_ns, fp)
                        })
                        .collect()
                } else {
                    let workers = std::thread::available_parallelism()
                        .map(|n| n.get())
                        .unwrap_or(1)
                        .clamp(1, 8);
                    let chunk = misses.len().div_ceil(workers);
                    std::thread::scope(|s| {
                        let handles: Vec<_> = misses
                            .chunks(chunk)
                            .map(|slice| {
                                s.spawn(move || {
                                    slice
                                        .iter()
                                        .map(|(dir, key, size, mtime_ns)| {
                                            let fp = read_antigravity_first_prompt_in_dir(dir);
                                            (key.clone(), *size, *mtime_ns, fp)
                                        })
                                        .collect::<Vec<_>>()
                                })
                            })
                            .collect();
                        let mut res = Vec::new();
                        for h in handles {
                            if let Ok(part) = h.join() {
                                res.extend(part);
                            }
                        }
                        res
                    })
                };
            for (key, size, mtime_ns, fp) in parsed {
                match fp {
                    Some(fp) => {
                        if let Ok(json) = serde_json::to_string(&fp) {
                            self.file_cache.put_raw(key, size, mtime_ns, json);
                        }
                        out.push(fp);
                    }
                    None => {
                        self.file_cache.put_raw(key, size, mtime_ns, String::new());
                    }
                }
            }
        }

        if self.scope.is_all() && std::fs::read_dir(brain).is_ok() {
            self.file_cache.prune_missing = true;
        }
        out
    }
}

fn index_first_prompts<'a>(
    first_prompts: &'a [AntigravityFirstPrompt],
) -> HashMap<&'a str, Vec<&'a AntigravityFirstPrompt>> {
    let mut by_text: HashMap<&'a str, Vec<&'a AntigravityFirstPrompt>> =
        HashMap::with_capacity(first_prompts.len());
    for first in first_prompts {
        by_text.entry(first.text.as_str()).or_default().push(first);
    }
    by_text
}

#[derive(Default, Clone, Debug)]
pub struct AntigravitySummary {
    pub title: String,
    pub ts: i64,
}

/// The prompt that opened a conversation, read from its transcript's first step.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AntigravityFirstPrompt {
    pub session: String,
    pub text: String,
    pub ts: i64,
}

fn read_antigravity_summaries(db_path: &Path) -> HashMap<String, AntigravitySummary> {
    let mut out = HashMap::new();
    if !db_path.is_file() {
        return out;
    }
    let Ok(conn) = crate::agent_store::open_agent_store(db_path) else {
        return out;
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT conversation_id, title, CAST(last_modified_time AS TEXT) FROM conversation_summaries",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    }) else {
        return out;
    };
    for (id, title, modified) in rows.flatten() {
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            continue;
        };
        out.insert(
            id,
            AntigravitySummary {
                title: title.unwrap_or_default(),
                ts: modified.as_deref().map(parse_iso8601_seconds).unwrap_or(0),
            },
        );
    }
    out
}

fn read_first_line_bounded(path: &Path, limit: usize) -> Option<Vec<u8>> {
    use std::io::{BufRead, BufReader, Read};
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(4096, file.take(limit as u64));
    let mut buf = Vec::with_capacity(1024);
    reader.read_until(b'\n', &mut buf).ok()?;
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    Some(buf)
}

fn read_antigravity_first_prompt_in_dir(dir: &Path) -> Option<AntigravityFirstPrompt> {
    let session = dir.file_name().and_then(|n| n.to_str())?.to_string();
    let transcript = dir.join(".system_generated/logs/transcript.jsonl");
    let first = read_first_line_bounded(&transcript, 64 * 1024)?;
    let v = parse_line(&first)?;
    if string_field(&v, "type") != Some("USER_INPUT") {
        return None;
    }
    let content = string_field(&v, "content")?;
    let text = tagged_text(content, "USER_REQUEST").and_then(visible_user_prompt)?;
    Some(AntigravityFirstPrompt {
        session,
        text,
        ts: string_field(&v, "created_at")
            .map(parse_iso8601_seconds)
            .unwrap_or(0),
    })
}
