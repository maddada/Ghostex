use std::fs;
use std::path::PathBuf;

use crate::agent::Agent;

use super::*;

/// The folder of Ghostex's copy of each Native Muse Code chat (`muse-chat-mirror/<sessionId>.jsonl`
/// in gxserver's state folder), written by gxserver's Muse Code driver (acp/driver_muse/mirror.rs).
pub fn muse_chat_copy_dir() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("muse-chat-mirror")
}

impl Scanner {
    // -----------------------------------------------------------------------
    // muse (Muse Code)
    // -----------------------------------------------------------------------

    /// CDXC:PromptSearch 2026-11-30 DECISION:
    /// User, asked whether Search by Prompt should read Muse Code's own files or the copy Ghostex keeps of each Muse Code chat (Q257): "Ghostex's copy". So Muse Code prompts come from Ghostex's copy (one chat row per line, plus a `museSession` line with the folder and model the chat started on), never from Muse Code's own session store, and only chats run in Ghostex are found.
    pub(super) fn scan_muse(&mut self) {
        let Ok(entries) = fs::read_dir(&self.muse_chat_copy_dir) else {
            return;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jsonl")
            })
            .collect();
        files.sort();
        for path in files {
            let Some(session) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let Ok(stat) = fs::metadata(&path) else {
                continue;
            };
            let Some(data) = read_all(&path) else {
                continue;
            };
            self.parse_muse_chat_copy(&data, &session, mtime_seconds(&stat));
        }
    }

    /// Parse one chat's copy; `ts` is the chat's last-active time.
    pub fn parse_muse_chat_copy(&mut self, data: &[u8], session: &str, ts: i64) {
        let mut project = String::new();
        let mut model = String::new();
        let mut prompts: Vec<String> = Vec::new();
        for line in data.split(|&b| b == b'\n') {
            let Some(v) = parse_line(line) else { continue };
            if let Some(header) = field(&v, "museSession") {
                project = string_field(header, "cwd").unwrap_or("").to_string();
                model = string_field(header, "model").unwrap_or("").to_string();
                continue;
            }
            if string_field(&v, "role") != Some("user") {
                continue;
            }
            let Some(text) = field(&v, "blocks").and_then(content_text) else {
                continue;
            };
            if let Some(text) = visible_user_prompt(&text) {
                prompts.push(text);
            }
        }
        for text in prompts {
            self.records.push(Record {
                agent: Agent::Muse,
                kind: RecordKind::User,
                interrupted: false,
                title: String::new(),
                text,
                project: project.clone(),
                session: session.to_string(),
                ts,
                meta: Meta {
                    model: model.clone(),
                    ..Default::default()
                },
            });
        }
    }
}
