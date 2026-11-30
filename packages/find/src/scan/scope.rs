//! Which conversations a history scan may read: all of them, or only the ones Ghostex started.
//!
//! CDXC:AgentDataAccess 2026-11-29 DECISION in server/src/agent_data_access.rs: with Read chats
//! from outside Ghostex off, Search by Prompt finds prompts and answers from the chats Ghostex
//! started only. A transcript file named after its conversation (Claude's `<id>.jsonl`, Codex's
//! `rollout-<time>-<id>.jsonl`) is skipped before it is opened; a history file shared by every
//! conversation (Claude's and Codex's `history.jsonl`, the agents' databases) is read and only the
//! scoped conversations' records are kept.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

/// Length of the conversation ids Claude and Codex give their transcript files (a UUID).
const UUID_LEN: usize = 36;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionScope(Option<Arc<HashSet<String>>>);

impl SessionScope {
    /// Every conversation on the computer.
    pub fn all() -> Self {
        Self(None)
    }

    /// Only these conversation ids (compared without case).
    pub fn only(ids: impl IntoIterator<Item = String>) -> Self {
        Self(Some(Arc::new(
            ids.into_iter().map(|id| id.to_lowercase()).collect(),
        )))
    }

    pub fn is_all(&self) -> bool {
        self.0.is_none()
    }

    /// Whether a record of this conversation may be kept. A record with no conversation id can't be
    /// told apart, so a scoped scan drops it.
    pub fn allows(&self, session: &str) -> bool {
        match &self.0 {
            None => true,
            Some(ids) => !session.is_empty() && ids.contains(&session.to_lowercase()),
        }
    }

    /// Whether a transcript file named after its conversation may be opened: its name is the id, or
    /// ends with it.
    pub fn allows_file(&self, path: &Path) -> bool {
        if self.is_all() {
            return true;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            return false;
        };
        if self.allows(stem) {
            return true;
        }
        stem.len() > UUID_LEN
            && stem.is_char_boundary(stem.len() - UUID_LEN)
            && self.allows(&stem[stem.len() - UUID_LEN..])
    }
}
