use std::fs;
use std::path::{Path, PathBuf};

use crate::agent::Agent;

use super::*;

/// A Muse Code session id (a UUID): hex digits and dashes, at most 64, starting with a hex digit
/// so it never reads as a flag. The same rule as `is_safe_session_id` in
/// server/src/acp/driver_muse/mirror.rs.
fn is_muse_session_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_hexdigit)
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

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
    ///
    /// CDXC:PromptSearch 2026-11-30 WHY:
    /// The copy's file name becomes the id `muse resume <id>` opens, and its header names the folder a result opens in, so only what the driver itself writes is taken: a name that is a Muse Code id (hex digits and dashes, as `is_safe_session_id` in server/src/acp/driver_muse/mirror.rs), a file that is not a symlink, and an absolute folder. A folder that no longer exists is kept, as for the other agents, so opening the prompt says the folder is gone.
    pub(super) fn scan_muse(&mut self) {
        let Some(dir) = self.muse_chat_copy_dir.clone() else {
            return;
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        let mut files: Vec<(String, PathBuf)> = entries
            .flatten()
            // `file_type` does not follow a symlink, so a linked file is never read.
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    return None;
                }
                let session = path.file_stem()?.to_str()?.to_string();
                is_muse_session_id(&session).then_some((session, path))
            })
            .collect();
        files.sort();
        for (session, path) in files {
            if !self.scope.allows(&session) {
                continue;
            }
            let Ok(stat) = fs::symlink_metadata(&path) else {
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
        if !is_muse_session_id(session) {
            return;
        }
        let mut project = String::new();
        let mut model = String::new();
        let mut prompts: Vec<String> = Vec::new();
        for line in data.split(|&b| b == b'\n') {
            let Some(v) = parse_line(line) else { continue };
            if let Some(header) = field(&v, "museSession") {
                project = string_field(header, "cwd")
                    .filter(|cwd| Path::new(cwd).is_absolute())
                    .unwrap_or("")
                    .to_string();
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
