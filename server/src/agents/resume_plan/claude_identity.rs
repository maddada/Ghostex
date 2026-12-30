use std::path::PathBuf;

use serde_json::Value;

use crate::agent_hooks::read_claude_hook_surface_records;
use crate::resume_lookup::expand_home;

fn written_transcript(path: Option<&str>) -> Option<PathBuf> {
    path.map(expand_home).filter(|path| path.is_file())
}

/// When the pane's earlier conversations were set aside, in seconds: Start fresh writes a number
/// (session_chat_send_failure.rs), a chat that changes its agent a date (joined_chat/switch.rs).
///
/// CDXC:SessionIdentity 2026-12-31 WHY:
/// Only the number was read. A chat that went from Claude to another Claude agent and was reloaded before its first message opened the first agent's conversation again, instead of the new one's.
pub(super) fn set_aside_seconds(at: &Value) -> Option<f64> {
    at.as_f64().or_else(|| {
        let at = chrono::DateTime::parse_from_rfc3339(at.as_str()?).ok()?;
        Some(at.timestamp_millis() as f64 / 1000.0)
    })
}

/// The id a chat starts Claude with when its earlier conversations were set aside and the new one
/// has not reported an id yet. Without one the start is looked up by the chat's title, which is
/// still the first agent's, and finds its conversation. The same for every reading of the plan, so
/// what is shown is what starts.
fn own_new_id(surface_id: &str, set_aside_at: f64) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{surface_id}\n{set_aside_at}"));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// CDXC:SessionIdentity 2026-09-24 WHY:
/// A Claude that starts in a pane and never receives a prompt reports a conversation id through its hooks but never writes a transcript, and before the transcript guard such an id replaced the pane's real conversation (session G3aa6 on 2026-09-21). Resuming it fails with "No conversation found", so a stored id with no transcript on disk resumes the newest conversation this pane wrote instead; its next hook event stores the repaired id.
/// CDXC:SessionIdentity 2026-11-09 WHY:
/// GitHub #521: a Claude session that kept no id at all woke by its title, and the title lookup failed ("Unable to find restorable Claude session id"), although this pane's hooks had named its conversation. A session with no id now takes the newest conversation this pane's hooks named and wrote, the same record the repair above trusts, before falling back to the title.
pub(super) fn written_claude_identity(
    surface_id: Option<&str>,
    agent_session_id: Option<String>,
    agent_session_path: Option<String>,
    set_aside_before: Option<f64>,
) -> (Option<String>, Option<String>) {
    let Some(surface_id) = surface_id else {
        return (agent_session_id, agent_session_path);
    };
    // Start fresh sets aside every conversation the pane named before it (`forget_conversation`
    // in session_chat_send_failure.rs).
    let read_records = || {
        let mut records =
            read_claude_hook_surface_records(&crate::paths::get_gxserver_paths(None), surface_id);
        records.retain(|record| set_aside_before.is_none_or(|cutoff| record.updated_at > cutoff));
        records
    };
    let Some(stored_id) = agent_session_id.as_deref() else {
        if written_transcript(agent_session_path.as_deref()).is_some() {
            return (agent_session_id, agent_session_path);
        }
        let records = read_records();
        return match records
            .iter()
            .rev()
            .find(|record| written_transcript(record.agent_session_path.as_deref()).is_some())
        {
            Some(record) => (
                Some(record.agent_session_id.clone()),
                record.agent_session_path.clone(),
            ),
            None => (
                set_aside_before.map(|cutoff| own_new_id(surface_id, cutoff)),
                agent_session_path,
            ),
        };
    };
    if written_transcript(agent_session_path.as_deref()).is_some() {
        return (agent_session_id, agent_session_path);
    }
    let records = read_records();
    if records.iter().any(|record| {
        record.agent_session_id == stored_id
            && written_transcript(record.agent_session_path.as_deref()).is_some()
    }) {
        return (agent_session_id, agent_session_path);
    }
    let Some(replacement) = records.iter().rev().find(|record| {
        record.agent_session_id != stored_id
            && written_transcript(record.agent_session_path.as_deref()).is_some()
    }) else {
        return (agent_session_id, agent_session_path);
    };
    if crate::agent_transcripts::find_claude_transcript(stored_id).is_some() {
        return (agent_session_id, agent_session_path);
    }
    (
        Some(replacement.agent_session_id.clone()),
        replacement.agent_session_path.clone(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{own_new_id, set_aside_seconds};

    #[test]
    fn both_ways_to_write_the_time_are_read() {
        assert_eq!(set_aside_seconds(&json!(1798753308.5)), Some(1798753308.5));
        assert_eq!(
            set_aside_seconds(&json!("1970-01-01T00:01:00.500123456+00:00")),
            Some(60.5)
        );
        assert_eq!(set_aside_seconds(&json!("soon")), None);
        assert_eq!(set_aside_seconds(&json!(null)), None);
    }

    #[test]
    fn a_new_start_has_one_id_per_chat_and_switch() {
        let id = own_new_id("S1-P1-G1", 60.5);
        assert!(uuid::Uuid::parse_str(&id).is_ok());
        assert_eq!(id, own_new_id("S1-P1-G1", 60.5));
        assert_ne!(id, own_new_id("S1-P1-G1", 61.5));
        assert_ne!(id, own_new_id("S1-P1-G2", 60.5));
    }
}
