use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::agent::Agent;
use crate::wyhash::Wyhash;

use super::*;

// CDXC:PromptSearch 2026-06-28-07:49:
// Codex session transcripts emit current user prompt blocks as `input_text` as
// well as the older `text` shape. Accept both and keep the derived cache at v5
// so sessions previously cached as zero-record parses are rebuilt.
const CODEX_CACHE_VERSION: i64 = 5;

impl Scanner {
    // -----------------------------------------------------------------------
    // codex
    // -----------------------------------------------------------------------

    pub(super) fn scan_codex(&mut self) {
        self.load_codex_session_index_titles();
        for path in self.codex_paths("history.jsonl") {
            if let Some(data) = read_all(&path) {
                self.parse_codex_history(&data);
            }
        }
        self.scan_codex_sessions();
        self.apply_codex_session_projects();
    }

    fn load_codex_session_index_titles(&mut self) {
        for path in self.codex_paths("session_index.jsonl") {
            if let Some(data) = read_all(&path) {
                self.load_codex_titles(&data);
            }
        }
    }

    fn load_codex_titles(&mut self, data: &[u8]) {
        for line in data.split(|&b| b == b'\n') {
            let Some(v) = parse_line(line) else { continue };
            let Some(session_id) = string_field(&v, "id") else {
                continue;
            };
            if session_id.is_empty() {
                continue;
            }
            let session_id = session_id.to_string();
            let Some(title) = title_from_object(&v) else {
                continue;
            };
            self.codex_titles.insert(session_id, title);
        }
    }

    fn codex_title_for_session(&self, session_id: &str) -> Option<String> {
        if session_id.is_empty() {
            return None;
        }
        self.codex_titles.get(session_id).cloned()
    }

    fn put_codex_project_if_absent(&mut self, session_id: &str, project: &str) {
        if session_id.is_empty() || project.is_empty() {
            return;
        }
        self.codex_projects
            .entry(session_id.to_string())
            .or_insert_with(|| project.to_string());
    }

    // CDXC:PromptSearch 2026-06-11-10:02:
    // Project-filtered browsing must include Codex history rows for the selected
    // project even when legacy ~/.codex/history.jsonl records omit cwd. Backfill
    // missing Codex projects by session id instead of guessing.
    fn apply_codex_session_projects(&mut self) {
        let pairs: Vec<(String, String)> = self
            .records
            .iter()
            .filter(|rec| {
                rec.agent == Agent::Codex && !rec.session.is_empty() && !rec.project.is_empty()
            })
            .map(|rec| (rec.session.clone(), rec.project.clone()))
            .collect();
        for (session, project) in pairs {
            self.put_codex_project_if_absent(&session, &project);
        }

        for rec in &mut self.records {
            if rec.agent != Agent::Codex || rec.session.is_empty() || !rec.project.is_empty() {
                continue;
            }
            if let Some(project) = self.codex_projects.get(&rec.session) {
                rec.project = project.clone();
            }
        }
    }

    fn scan_codex_sessions(&mut self) {
        let bases = self.codex_paths("sessions");
        let mut files: Vec<PathBuf> = Vec::new();
        for year in bases.iter().flat_map(|base| read_dir_sorted(base)) {
            for month in read_dir_sorted(&year) {
                for day in read_dir_sorted(&month) {
                    let Ok(entries) = fs::read_dir(&day) else {
                        continue;
                    };
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_file()
                            && path.extension().and_then(|e| e.to_str()) == Some("jsonl")
                        {
                            files.push(path);
                        }
                    }
                }
            }
        }
        files.sort();
        for path in &files {
            // A rollout of a conversation outside the scope is never opened (scope.rs).
            if self.scope.allows_file(path) {
                self.scan_codex_session_cached(path);
            }
        }
        // Only prune after a readable listing: an unreadable sessions folder lists nothing and must not empty the cache.
        if bases.iter().all(|base| fs::read_dir(base).is_ok()) {
            self.prune_codex_cache(&files);
        }
    }

    // CDXC:PromptSearch 2026-11-26 WHY: each cache file belongs to one rollout path, and nothing reads it once that rollout is gone (Codex deleted or archived it), so the folder grew without bound (6,480 files, 50 MB, for 293 live rollouts on the user's Mac, leak audit row 12). Drop the files no listed rollout maps to. The day of grace spares a file another scanner just wrote for a rollout created after this listing; a wrongly dropped file only costs one re-parse.
    fn prune_codex_cache(&self, files: &[PathBuf]) {
        const GRACE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
        let keep: std::collections::HashSet<PathBuf> = files
            .iter()
            .filter_map(|path| self.codex_cache_path(path))
            .collect();
        let dir = self.cache_root.join("codex-sessions-v5");
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        let now = std::time::SystemTime::now();
        for entry in entries.flatten() {
            let path = entry.path();
            if keep.contains(&path) || path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let old_enough = meta
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= GRACE);
            if meta.is_file() && old_enough {
                let _ = fs::remove_file(&path);
            }
        }
    }

    fn scan_codex_session_cached(&mut self, source_path: &Path) {
        let Ok(stat) = fs::metadata(source_path) else {
            return;
        };
        let fallback_ts = mtime_seconds(&stat);
        let Some(stamp) = stamp_from_stat(&stat) else {
            self.load_codex_session_metadata(source_path);
            self.scan_codex_session_uncached(source_path, fallback_ts, stat.len());
            return;
        };
        let Some(cache_path) = self.codex_cache_path(source_path) else {
            self.load_codex_session_metadata(source_path);
            self.scan_codex_session_uncached(source_path, fallback_ts, stat.len());
            return;
        };
        let record_start = self.records.len();
        if let Some(data) = read_all(&cache_path) {
            if let Some(has_meta) = self.parse_codex_cache(&data, source_path, &stamp) {
                if !has_meta && self.records.len() == record_start {
                    self.load_codex_session_metadata(source_path);
                }
                return;
            }
        }
        if let Some(pair) = self.scan_codex_session_uncached(source_path, fallback_ts, stat.len()) {
            self.save_codex_cache(
                &cache_path,
                source_path,
                &stamp,
                record_start,
                pair.as_ref(),
            );
        }
    }

    /// Read only the head of a transcript to pick up `session_meta`, which is
    /// the first line Codex writes.
    fn load_codex_session_metadata(&mut self, source_path: &Path) {
        let Some(data) = read_prefix(source_path, 64 * 1024) else {
            return;
        };
        for line in data.split(|&b| b == b'\n') {
            let Some(v) = parse_line(line) else { continue };
            if self.record_codex_session_metadata(&v) {
                return;
            }
        }
    }

    fn record_codex_session_metadata(&mut self, v: &Value) -> bool {
        let Some(typ) = string_field(v, "type") else {
            return false;
        };
        if typ != "session_meta" {
            return false;
        }
        let Some(payload) = field(v, "payload") else {
            return true;
        };
        if !payload.is_object() {
            return true;
        }
        let Some(session_id) = string_field(payload, "id").map(str::to_string) else {
            return true;
        };
        let Some(cwd) = string_field(payload, "cwd").map(str::to_string) else {
            return true;
        };
        self.put_codex_project_if_absent(&session_id, &cwd);
        true
    }

    fn scan_codex_session_uncached(
        &mut self,
        source_path: &Path,
        fallback_ts: i64,
        source_size: u64,
    ) -> Option<Option<(String, String)>> {
        if source_size > MAX_HISTORY_FILE_BYTES {
            return self.scan_codex_session_streaming(source_path, fallback_ts);
        }
        match read_all(source_path) {
            Some(data) => Some(self.parse_codex_session_with_last_active(&data, fallback_ts)),
            None => self.scan_codex_session_streaming(source_path, fallback_ts),
        }
    }

    // CDXC:PromptSearch 2026-06-28-07:49:
    // Large Codex transcripts must still be indexed instead of disappearing at
    // the bounded whole-file read limit. Stream them so prompt extraction stays
    // proportional to the retained prompt text, not the full transcript size.
    fn scan_codex_session_streaming(
        &mut self,
        source_path: &Path,
        fallback_ts: i64,
    ) -> Option<Option<(String, String)>> {
        let Ok(file) = fs::File::open(source_path) else {
            return None;
        };
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut state = CodexSessionParseState {
            record_start: self.records.len(),
            fallback_ts,
            ..Default::default()
        };
        let mut line: Vec<u8> = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => return None,
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            let owned = std::mem::take(&mut line);
            self.parse_codex_session_line(&owned, &mut state);
            line = owned;
        }
        self.finalize_codex_session_records(&state);
        let meta_pair = (!state.session_id.is_empty() && !state.cwd.is_empty())
            .then_some((state.session_id, state.cwd));
        Some(meta_pair)
    }

    fn codex_cache_path(&self, source_path: &Path) -> Option<PathBuf> {
        let mut h = Wyhash::new(0);
        h.update(source_path.to_str()?.as_bytes());
        let id = h.finish();
        Some(
            self.cache_root
                .join("codex-sessions-v5")
                .join(format!("{id:016x}.jsonl")),
        )
    }

    fn save_codex_cache(
        &self,
        cache_path: &Path,
        source_path: &Path,
        stamp: &SourceStamp,
        record_start: usize,
        session_meta: Option<&(String, String)>,
    ) {
        let mut out = String::new();
        let mut header = serde_json::json!({
            "kind": "header",
            "version": CODEX_CACHE_VERSION,
            "source": source_path.to_string_lossy(),
            "source_size": stamp.size_text,
            "source_mtime_ns": stamp.mtime_text,
        });
        if let Some((sid, cwd)) = session_meta {
            header["session_id"] = serde_json::json!(sid);
            header["cwd"] = serde_json::json!(cwd);
        }
        out.push_str(&header.to_string());
        out.push('\n');
        for rec in &self.records[record_start..] {
            let line = serde_json::json!({
                "kind": "record",
                "title": rec.title,
                "text": rec.text,
                "project": rec.project,
                "session": rec.session,
                "ts": rec.ts,
                "provider": rec.meta.provider,
                "model": rec.meta.model,
                "thinking": rec.meta.thinking,
                "plan": rec.meta.plan,
                "input": rec.meta.usage.input,
                "output": rec.meta.usage.output,
                "cache_read": rec.meta.usage.cache_read,
                "cache_write": rec.meta.usage.cache_write,
                "total": rec.meta.usage.total,
                "context_window": rec.meta.usage.context_window,
                "rate_percent": rec.meta.usage.rate_percent,
                "cost": rec.meta.usage.cost,
            });
            out.push_str(&line.to_string());
            out.push('\n');
        }
        out.push_str("{\"kind\":\"footer\"}\n");
        if let Some(dir) = cache_path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(cache_path, out);
    }

    fn parse_codex_cache(
        &mut self,
        data: &[u8],
        source_path: &Path,
        stamp: &SourceStamp,
    ) -> Option<bool> {
        let record_start = self.records.len();
        let mut lines = data.split(|&b| b == b'\n');
        let header_line = lines.next()?;
        let header: CodexCacheHeader = serde_json::from_slice(header_line).ok()?;
        if header.kind.as_deref() != Some("header")
            || header.version != Some(CODEX_CACHE_VERSION)
            || header.source.as_deref() != Some(source_path.to_string_lossy().as_ref())
            || header.source_size.as_deref() != Some(stamp.size_text.as_str())
            || header.source_mtime_ns.as_deref() != Some(stamp.mtime_text.as_str())
        {
            return None;
        }

        let mut has_meta = false;
        if let (Some(sid), Some(cwd)) = (header.session_id.as_deref(), header.cwd.as_deref()) {
            if !sid.is_empty() && !cwd.is_empty() {
                self.put_codex_project_if_absent(sid, cwd);
                has_meta = true;
            }
        }

        let mut saw_footer = false;
        for line in lines {
            if line.is_empty() {
                continue;
            }
            if line == b"{\"kind\":\"footer\"}" || line == b"{\"kind\":\"footer\"}\r" {
                saw_footer = true;
                break;
            }
            let Ok(row) = serde_json::from_slice::<CodexCacheRecord>(line) else {
                continue;
            };
            match row.kind.as_deref() {
                Some("footer") => {
                    saw_footer = true;
                    break;
                }
                Some("record") => {}
                _ => continue,
            }
            let Some(text) = row.text.as_deref().and_then(visible_user_prompt) else {
                continue;
            };
            let session = row.session.unwrap_or_default();
            let project = row.project.unwrap_or_default();
            if !session.is_empty() && !project.is_empty() {
                has_meta = true;
            }
            let title = self
                .codex_title_for_session(&session)
                .or(row.title)
                .unwrap_or_default();
            self.records.push(Record {
                agent: Agent::Codex,
                kind: RecordKind::User,
                interrupted: false,
                title,
                text,
                project,
                session,
                ts: normalize_timestamp(row.ts.unwrap_or(0)),
                meta: Meta {
                    provider: row.provider.unwrap_or_default(),
                    model: row.model.unwrap_or_default(),
                    thinking: row.thinking.unwrap_or_default(),
                    plan: row.plan.unwrap_or_default(),
                    profile: String::new(),
                    usage: Usage {
                        input: row.input.unwrap_or(0),
                        output: row.output.unwrap_or(0),
                        cache_read: row.cache_read.unwrap_or(0),
                        cache_write: row.cache_write.unwrap_or(0),
                        total: row.total.unwrap_or(0),
                        context_window: row.context_window.unwrap_or(0),
                        rate_percent: row.rate_percent.unwrap_or(0.0),
                        cost: row.cost.unwrap_or(0.0),
                    },
                },
            });
        }
        if saw_footer {
            return Some(has_meta);
        }
        self.records.truncate(record_start);
        None
    }

    /// Parse `~/.codex/history.jsonl` content.
    pub fn parse_codex_history(&mut self, data: &[u8]) {
        for line in data.split(|&b| b == b'\n') {
            if line.is_empty() {
                continue;
            }
            let Ok(row) = serde_json::from_slice::<CodexHistoryLine>(line) else {
                continue;
            };
            let row_title = row.first_clean_title();
            let Some(text) = row.text else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let session = row.session_id.unwrap_or_default();
            let ts = row.ts.unwrap_or(0);
            let title = self
                .codex_title_for_session(&session)
                .or(row_title)
                .unwrap_or_default();
            self.records.push(Record {
                agent: Agent::Codex,
                kind: RecordKind::User,
                interrupted: false,
                title,
                text,
                project: String::new(),
                session,
                ts,
                meta: Meta::default(),
            });
        }
    }

    pub fn parse_codex_session(&mut self, data: &[u8]) {
        let _ = self.parse_codex_session_with_last_active(data, 0);
    }

    fn parse_codex_session_with_last_active(
        &mut self,
        data: &[u8],
        fallback_ts: i64,
    ) -> Option<(String, String)> {
        let mut state = CodexSessionParseState {
            record_start: self.records.len(),
            fallback_ts,
            ..Default::default()
        };
        for line in data.split(|&b| b == b'\n') {
            self.parse_codex_session_line(line, &mut state);
        }
        self.finalize_codex_session_records(&state);
        (!state.session_id.is_empty() && !state.cwd.is_empty())
            .then_some((state.session_id, state.cwd))
    }

    fn finalize_codex_session_records(&mut self, state: &CodexSessionParseState) {
        if state.record_start >= self.records.len() {
            return;
        }
        if !state.session_title.is_empty() {
            self.apply_title_to_session_records(state.record_start, &state.session_title);
        }
        self.apply_meta_to_session_records(state.record_start, &state.meta);
    }

    fn parse_codex_session_line(&mut self, line: &[u8], state: &mut CodexSessionParseState) {
        if line.is_empty() {
            return;
        }
        // Skip assistant messages, reasoning, and tool calls without paying for full JSON parse.
        if line.len() > 256 {
            let head = &line[..256];
            let keep = contains(head, b"\"session_meta\"")
                || contains(head, b"\"token_count\"")
                || (contains(head, b"\"response_item\"") && contains(head, b"\"user\""));
            if !keep {
                return;
            }
        }
        let Some(v) = parse_line(line) else { return };
        let line_ts = timestamp_from_object(&v);
        let Some(typ) = string_field(&v, "type").map(str::to_string) else {
            return;
        };

        if typ == "session_meta" {
            self.record_codex_session_metadata(&v);
            let Some(payload) = field(&v, "payload") else {
                return;
            };
            if !payload.is_object() {
                return;
            }
            if let Some(cwd) = string_field(payload, "cwd") {
                state.cwd = cwd.to_string();
            }
            if let Some(id) = string_field(payload, "id") {
                state.session_id = id.to_string();
                if let Some(title) = self.codex_title_for_session(&state.session_id) {
                    state.session_title = title;
                }
            }
            if state.session_title.is_empty() {
                if let Some(title) = title_from_object(payload) {
                    state.session_title = title;
                }
            }
            if let Some(provider) = string_field(payload, "model_provider") {
                state.meta.provider = provider.to_string();
            }
            return;
        }

        if typ == "event_msg" {
            let Some(payload) = field(&v, "payload") else {
                return;
            };
            let Some(ptype) = string_field(payload, "type") else {
                return;
            };
            if ptype != "token_count" {
                return;
            }
            if let Some(info) = field(payload, "info") {
                if info.is_object() {
                    if let Some(cw) = field(info, "model_context_window") {
                        state.meta.usage.context_window = int_val(Some(cw));
                    }
                    if let Some(u) = field(info, "total_token_usage") {
                        if u.is_object() {
                            if let Some(x) = field(u, "input_tokens") {
                                state.meta.usage.input = int_val(Some(x));
                            }
                            if let Some(x) = field(u, "output_tokens") {
                                state.meta.usage.output = int_val(Some(x));
                            }
                            if let Some(x) = field(u, "cached_input_tokens") {
                                state.meta.usage.cache_read = int_val(Some(x));
                            }
                            if let Some(x) = field(u, "total_tokens") {
                                state.meta.usage.total = int_val(Some(x));
                            }
                        }
                    }
                }
            }
            if let Some(rl) = field(payload, "rate_limits") {
                if rl.is_object() {
                    if let Some(primary) = field(rl, "primary") {
                        if primary.is_object() {
                            if let Some(x) = field(primary, "used_percent") {
                                state.meta.usage.rate_percent = float_val(Some(x));
                            }
                        }
                    }
                    if let Some(plan) = string_field(rl, "plan_type") {
                        state.meta.plan = plan.to_string();
                    }
                }
            }
            return;
        }

        if typ != "response_item" {
            return;
        }
        let Some(payload) = field(&v, "payload") else {
            return;
        };
        if string_field(payload, "type") != Some("message") {
            return;
        }
        if string_field(payload, "role") != Some("user") {
            return;
        }
        let Some(content) = field(payload, "content") else {
            return;
        };
        let Some(text) = content_text(content) else {
            return;
        };
        let Some(text) = visible_user_prompt(&text) else {
            return;
        };
        self.records.push(Record {
            agent: Agent::Codex,
            kind: RecordKind::User,
            interrupted: false,
            title: String::new(),
            text,
            project: state.cwd.clone(),
            session: state.session_id.clone(),
            ts: if state.fallback_ts > 0 {
                state.fallback_ts
            } else {
                line_ts
            },
            meta: Meta::default(),
        });
    }

    pub(super) fn apply_meta_to_session_records(&mut self, start: usize, meta: &Meta) {
        for rec in &mut self.records[start..] {
            rec.meta = meta.clone();
        }
    }

    pub(super) fn apply_title_to_session_records(&mut self, start: usize, title: &str) {
        for rec in &mut self.records[start..] {
            rec.title = title.to_string();
        }
    }
}

#[derive(Default)]
struct CodexSessionParseState {
    cwd: String,
    session_id: String,
    session_title: String,
    meta: Meta,
    record_start: usize,
    fallback_ts: i64,
}

#[derive(serde::Deserialize)]
struct CodexCacheHeader {
    kind: Option<String>,
    version: Option<i64>,
    source: Option<String>,
    source_size: Option<String>,
    source_mtime_ns: Option<String>,
    session_id: Option<String>,
    cwd: Option<String>,
}

#[derive(serde::Deserialize)]
struct CodexCacheRecord {
    kind: Option<String>,
    title: Option<String>,
    text: Option<String>,
    project: Option<String>,
    session: Option<String>,
    ts: Option<i64>,
    provider: Option<String>,
    model: Option<String>,
    thinking: Option<String>,
    plan: Option<String>,
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    total: Option<u64>,
    context_window: Option<u64>,
    rate_percent: Option<f64>,
    cost: Option<f64>,
}

#[derive(serde::Deserialize)]
struct CodexHistoryLine {
    text: Option<String>,
    session_id: Option<String>,
    ts: Option<i64>,
    thread_name: Option<String>,
    #[serde(rename = "threadName")]
    thread_name_camel: Option<String>,
    title: Option<String>,
    session_title: Option<String>,
    #[serde(rename = "sessionTitle")]
    session_title_camel: Option<String>,
    name: Option<String>,
}

impl CodexHistoryLine {
    fn first_clean_title(&self) -> Option<String> {
        for candidate in [
            self.thread_name.as_deref(),
            self.thread_name_camel.as_deref(),
            self.title.as_deref(),
            self.session_title.as_deref(),
            self.session_title_camel.as_deref(),
            self.name.as_deref(),
        ] {
            if let Some(title) = candidate.and_then(clean_title) {
                return Some(title);
            }
        }
        None
    }
}
