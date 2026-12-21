use std::collections::HashMap;
use std::path::PathBuf;

use crate::agent::Agent;

use super::file_cache::{AgentFileCache, ScanCacheDb};
use super::*;

#[derive(Default)]
pub struct Scanner {
    pub(super) home: PathBuf,
    pub(super) cache_root: PathBuf,
    pub records: Vec<Record>,
    pub(super) claude_titles: HashMap<String, String>,
    pub(super) codex_titles: HashMap<String, String>,
    pub(super) codex_projects: HashMap<String, String>,
    /// Set when an opencode DB exists but could not be read.
    pub opencode_error: Option<String>,
    /// Set when Empryo's thread index exists but could not be read.
    pub empryo_error: Option<String>,
    /// The conversations this scan may read (`SessionScope::all` unless set).
    pub scope: SessionScope,
    /// The folder of Ghostex's copy of each Native Muse Code chat, read only when a caller sets it
    /// (`muse_chat_copy_dir`), so a scan of another home never reads this computer's chats.
    pub muse_chat_copy_dir: Option<PathBuf>,
    /// The Codex history of coordinators' workers, read only when a caller sets it
    /// (`codex_worker_history`), for the same reason.
    pub codex_worker_history: Option<PathBuf>,
    /// Per-agent derived file scan cache (loaded once in `scan_all` and flushed once at the end).
    pub(super) file_cache: AgentFileCache,
}

impl Scanner {
    pub fn new(home: impl Into<PathBuf>, cache_root: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            cache_root: cache_root.into(),
            ..Default::default()
        }
    }

    pub(super) fn path(&self, suffix: &str) -> PathBuf {
        self.home.join(suffix)
    }

    /// A file of each Codex history: Codex's own folder, which on Windows sits in the Profile
    /// folder whatever HOME says (`ghostex_paths::agent_homes`), and the workers'.
    pub(super) fn codex_paths(&self, suffix: &str) -> Vec<PathBuf> {
        std::iter::once(ghostex_paths::agent_homes::codex_default_home(&self.home))
            .chain(self.codex_worker_history.clone())
            .map(|home| home.join(suffix))
            .collect()
    }

    /// A file in Claude Code's own folder, which on Windows sits under USERPROFILE whatever HOME
    /// says (`ghostex_paths::agent_homes`).
    pub(super) fn claude_path(&self, suffix: &str) -> PathBuf {
        ghostex_paths::agent_homes::claude_default_home(&self.home).join(suffix)
    }

    pub fn scan_all(&mut self) {
        let mut cache_db = ScanCacheDb::open(&self.cache_root);
        let mut cached_by_agent = cache_db
            .as_ref()
            .map(ScanCacheDb::load_all)
            .unwrap_or_default();

        let home = &self.home;
        let cache_root = &self.cache_root;
        let scope = &self.scope;
        let muse_dir = &self.muse_chat_copy_dir;
        let codex_workers = &self.codex_worker_history;

        let make_sub = |existing: HashMap<String, file_cache::CachedEntry>| {
            let mut sub = Scanner::new(home.clone(), cache_root.clone());
            sub.scope = scope.clone();
            sub.muse_chat_copy_dir = muse_dir.clone();
            sub.codex_worker_history = codex_workers.clone();
            sub.file_cache.existing = existing;
            sub
        };

        let claude_cache = cached_by_agent
            .remove(Agent::Claude.label())
            .unwrap_or_default();
        let codex_cache = cached_by_agent
            .remove(Agent::Codex.label())
            .unwrap_or_default();
        let pi_cache = cached_by_agent
            .remove(Agent::Pi.label())
            .unwrap_or_default();
        let cursor_cache = cached_by_agent
            .remove(Agent::Cursor.label())
            .unwrap_or_default();
        let grok_cache = cached_by_agent
            .remove(Agent::Grok.label())
            .unwrap_or_default();
        let agy_cache = cached_by_agent
            .remove(Agent::Antigravity.label())
            .unwrap_or_default();
        let omp_cache = cached_by_agent
            .remove(Agent::Omp.label())
            .unwrap_or_default();

        let (
            claude,
            codex,
            pi,
            opencode,
            cursor,
            grok,
            empryo,
            antigravity,
            hermes,
            copilot,
            droid,
            omp,
            zcode,
            muse,
        ) = std::thread::scope(|s| {
            let h_claude = s.spawn(|| {
                let mut sub = make_sub(claude_cache);
                sub.scan_claude();
                sub
            });
            let h_codex = s.spawn(|| {
                let mut sub = make_sub(codex_cache);
                sub.scan_codex();
                sub
            });
            let h_pi = s.spawn(|| {
                let mut sub = make_sub(pi_cache);
                sub.scan_pi();
                sub
            });
            let h_opencode = s.spawn(|| {
                let mut sub = make_sub(HashMap::new());
                sub.scan_opencode();
                sub
            });
            let h_cursor = s.spawn(|| {
                let mut sub = make_sub(cursor_cache);
                sub.scan_cursor();
                sub
            });
            let h_grok = s.spawn(|| {
                let mut sub = make_sub(grok_cache);
                sub.scan_grok();
                sub
            });
            let h_empryo = s.spawn(|| {
                let mut sub = make_sub(HashMap::new());
                sub.scan_empryo();
                sub
            });
            let h_antigravity = s.spawn(|| {
                let mut sub = make_sub(agy_cache);
                sub.scan_antigravity();
                sub
            });
            let h_hermes = s.spawn(|| {
                let mut sub = make_sub(HashMap::new());
                sub.scan_hermes();
                sub
            });
            let h_copilot = s.spawn(|| {
                let mut sub = make_sub(HashMap::new());
                sub.scan_copilot();
                sub
            });
            let h_droid = s.spawn(|| {
                let mut sub = make_sub(HashMap::new());
                sub.scan_droid();
                sub
            });
            let h_omp = s.spawn(|| {
                let mut sub = make_sub(omp_cache);
                sub.scan_omp();
                sub
            });
            let h_zcode = s.spawn(|| {
                let mut sub = make_sub(HashMap::new());
                sub.scan_zcode();
                sub
            });
            let h_muse = s.spawn(|| {
                let mut sub = make_sub(HashMap::new());
                sub.scan_muse();
                sub
            });
            (
                h_claude.join().ok(),
                h_codex.join().ok(),
                h_pi.join().ok(),
                h_opencode.join().ok(),
                h_cursor.join().ok(),
                h_grok.join().ok(),
                h_empryo.join().ok(),
                h_antigravity.join().ok(),
                h_hermes.join().ok(),
                h_copilot.join().ok(),
                h_droid.join().ok(),
                h_omp.join().ok(),
                h_zcode.join().ok(),
                h_muse.join().ok(),
            )
        });

        let mut parts: [(Agent, Option<Scanner>); 14] = [
            (Agent::Claude, claude),
            (Agent::Codex, codex),
            (Agent::Pi, pi),
            (Agent::Opencode, opencode),
            (Agent::Cursor, cursor),
            (Agent::Grok, grok),
            (Agent::Empryo, empryo),
            (Agent::Antigravity, antigravity),
            (Agent::Hermes, hermes),
            (Agent::Copilot, copilot),
            (Agent::Droid, droid),
            (Agent::Omp, omp),
            (Agent::Zcode, zcode),
            (Agent::Muse, muse),
        ];
        let total_records: usize = parts
            .iter()
            .filter_map(|(_, p)| p.as_ref().map(|sub| sub.records.len()))
            .sum();
        self.records.reserve(total_records);
        let mut cache_batches: Vec<(Agent, AgentFileCache)> = Vec::new();
        for (agent, part) in &mut parts {
            if let Some(mut sub) = part.take() {
                if self.opencode_error.is_none() && sub.opencode_error.is_some() {
                    self.opencode_error = sub.opencode_error;
                }
                if self.empryo_error.is_none() && sub.empryo_error.is_some() {
                    self.empryo_error = sub.empryo_error;
                }
                self.records.extend(sub.records);
                let fc = std::mem::take(&mut sub.file_cache);
                if !fc.updates.is_empty() || fc.prune_missing {
                    cache_batches.push((*agent, fc));
                }
            }
        }
        if let Some(db) = cache_db.as_mut() {
            db.apply_updates(&cache_batches);
        }
        if !self.scope.is_all() {
            let scope = self.scope.clone();
            self.records.retain(|record| scope.allows(&record.session));
        }
        self.dedup();
    }

    /// Collapse identical (agent, kind, text) records, keeping the most recent
    /// occurrence (highest ts). Preserves first-seen ordering otherwise.
    pub fn dedup(&mut self) {
        let records = std::mem::take(&mut self.records);
        let mut seen: HashMap<u64, Vec<usize>> = HashMap::with_capacity(records.len());
        let mut out: Vec<Record> = Vec::with_capacity(records.len());
        for rec in records {
            let hash = crate::favorites::key_for_kind(rec.agent.label(), rec.kind, &rec.text);
            let bucket = seen.entry(hash).or_default();
            if let Some(&pos) = bucket.iter().find(|&&pos| {
                out[pos].agent == rec.agent
                    && out[pos].kind == rec.kind
                    && out[pos].text == rec.text
            }) {
                if rec.ts > out[pos].ts {
                    out[pos] = rec;
                }
            } else {
                bucket.push(out.len());
                out.push(rec);
            }
        }
        self.records = out;
    }
}
