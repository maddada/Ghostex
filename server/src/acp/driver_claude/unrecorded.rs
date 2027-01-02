//! The messages this host handed to Claude that Claude's transcript does not show yet.
//!
//! CDXC:SessionChat 2026-12-26 WHY:
//! GitHub #2286: Claude takes a message sent while it works off its stdin and keeps it in memory; the
//! transcript gets it only when the running turn ends or takes it in (seen with 2.1.350 and 2.1.358).
//! A Claude that does not answer an interrupt within four seconds is killed and resumed, so every
//! message it still held was gone, although the chat had been told each one was accepted: they stood
//! under "Thinking" for good. Each message now goes out under a uuid Claude writes into the row it
//! records, and stays listed here until that row (or the `queued_command` row naming it) is there.
//! After a restart what the transcript still lacks goes out again, oldest first and once:
//! - The transcript is read after the old process has ended, so nothing it recorded is repeated. A
//!   Claude that does not keep the uuid is matched by the message's text.
//! - After Stop, gxserver recovers any missing messages paused. The host must not also replay them.
//! - Slash commands are left out: Claude runs them itself, and `/compact` twice compacts twice.
//! - An idle Claude that has not recorded a message after `GIVEN_UP_AFTER` never will. It is
//!   forgotten here, which `unrecordedMessages` tells gxserver, so that its Not sent row and a later
//!   restart can never both send it (session_chat_native_watch.rs).

use super::*;

/// How long an idle Claude has to record a message before this host lets it go.
const GIVEN_UP_AFTER: Duration = Duration::from_secs(8);
/// How many stamped uuids are remembered, to tell our own rows from one another.
const STAMPED_REMEMBERED: usize = 64;

pub(super) struct SentMessage {
    uuid: String,
    message: Value,
    text: String,
    /// Claude's transcript, and its length, when the message went out.
    transcript: Option<PathBuf>,
    offset: u64,
    can_replay: bool,
}

#[derive(Default)]
pub(super) struct UnrecordedMessages {
    sent: Vec<SentMessage>,
    stamped: VecDeque<String>,
    idle_since: Option<Instant>,
}

fn transcript_of(native_session_id: Option<&str>) -> Option<PathBuf> {
    native_session_id.and_then(|id| transcript_path_for_session("claude", id))
}

fn length_of(transcript: Option<&Path>) -> u64 {
    transcript
        .and_then(|path| std::fs::metadata(path).ok())
        .map_or(0, |file| file.len())
}

impl UnrecordedMessages {
    /// Names `message` and lists it, right before it is written to Claude.
    pub(super) fn sending(
        &mut self,
        message: &mut Value,
        text: &str,
        native_session_id: Option<&str>,
    ) -> String {
        let uuid = uuid::Uuid::new_v4().to_string();
        message["uuid"] = json!(uuid);
        self.stamped.push_back(uuid.clone());
        if self.stamped.len() > STAMPED_REMEMBERED {
            self.stamped.pop_front();
        }
        self.idle_since = None;
        if !text.trim_start().starts_with('/') {
            let transcript = transcript_of(native_session_id);
            self.sent.push(SentMessage {
                uuid: uuid.clone(),
                message: message.clone(),
                text: text.to_string(),
                offset: length_of(transcript.as_deref()),
                transcript,
                can_replay: true,
            });
        }
        uuid
    }

    /// Keep tracking until Claude records the message or lets it go, even on a clean interrupt.
    pub(super) fn prevent_replay(&mut self) {
        for sent in &mut self.sent {
            sent.can_replay = false;
        }
    }

    pub(super) fn forget(&mut self, uuid: &str) {
        self.sent.retain(|sent| sent.uuid != uuid);
    }

    pub(super) fn clear(&mut self) {
        self.sent.clear();
    }

    pub(super) fn count(&self) -> usize {
        self.sent.len()
    }

    fn drop_recorded(&mut self, native_session_id: Option<&str>) {
        if self.sent.is_empty() {
            return;
        }
        let Some(transcript) = transcript_of(native_session_id) else {
            return;
        };
        let stamped = &self.stamped;
        self.sent.retain(|sent| {
            // Another conversation's file since (a fork, a restart without its id): read whole.
            let offset = if sent.transcript.as_ref() == Some(&transcript) {
                sent.offset
            } else {
                0
            };
            let rows = read_from(&transcript, offset).unwrap_or_default();
            !records(&rows, sent, stamped)
        });
    }
}

fn read_from(path: &Path, offset: u64) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut rows = Vec::new();
    file.read_to_end(&mut rows)?;
    Ok(String::from_utf8_lossy(&rows).into_owned())
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

/// Whether the transcript rows since a message went out record it.
fn records(rows: &str, sent: &SentMessage, stamped: &VecDeque<String>) -> bool {
    let text = squeezed(&sent.text);
    rows.lines().any(|line| {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        // Claude's own queue bookkeeping: a message it still holds in memory has such a row too.
        if row["type"] == "queue-operation" {
            return false;
        }
        if line.contains(&sent.uuid) {
            return true;
        }
        if row["type"] != "user" || row["isMeta"] == true || row["isSidechain"] == true {
            return false;
        }
        // Another message of ours, recorded under its own name.
        if row["uuid"]
            .as_str()
            .is_some_and(|uuid| stamped.iter().any(|known| known == uuid))
        {
            return false;
        }
        let content = &row["message"]["content"];
        if text.is_empty() {
            return content
                .as_array()
                .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "image"));
        }
        let recorded: String = match content {
            Value::String(words) => words.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join(" "),
            _ => String::new(),
        };
        squeezed(&recorded).contains(&text)
    })
}

/// Drops what Claude has recorded meanwhile, and what an idle Claude never will. Answers whether
/// anything is still waited for.
pub(super) fn settle(state: &Mutex<ClaudeState>) -> bool {
    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
    if s.unrecorded.sent.is_empty() {
        return false;
    }
    let native = s.native_session_id.clone();
    s.unrecorded.drop_recorded(native.as_deref());
    // A Claude that just died is restarted next, and gets them again.
    if s.working || s.child_exited || !s.pending_requests.is_empty() {
        s.unrecorded.idle_since = None;
    } else {
        let idle = *s.unrecorded.idle_since.get_or_insert_with(Instant::now);
        if idle.elapsed() >= GIVEN_UP_AFTER {
            s.unrecorded.clear();
        }
    }
    s.unrecorded.count() > 0
}

/// Sends a restarted Claude what the one before it never recorded, and says how many went out.
/// `own_turn` when nothing else is sent right after, so the first of them is the turn now running.
pub(super) fn resend(
    transport: &ClaudeTransport,
    state: &Mutex<ClaudeState>,
    own_turn: bool,
) -> usize {
    let messages: Vec<(String, Value)> = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let native = s.native_session_id.clone();
        s.unrecorded.drop_recorded(native.as_deref());
        // Once: a message lost twice is the user's to look at.
        s.unrecorded.sent.retain(|sent| sent.can_replay);
        s.unrecorded.idle_since = None;
        let transcript = transcript_of(native.as_deref());
        let offset = length_of(transcript.as_deref());
        for sent in &mut s.unrecorded.sent {
            sent.can_replay = false;
            sent.transcript = transcript.clone();
            sent.offset = offset;
            if let Some(native) = native.as_deref() {
                sent.message["session_id"] = json!(native);
            }
        }
        s.unrecorded
            .sent
            .iter()
            .map(|sent| (sent.uuid.clone(), sent.message.clone()))
            .collect()
    };
    let mut written = 0;
    for (uuid, message) in &messages {
        if own_turn && written == 0 {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.working = true;
            s.turn_is_command = false;
            s.turn_ran_no_model = false;
            s.last_turn_interrupted = false;
            s.turn_interrupt_requested = false;
            s.active_turn_auth_retried = false;
            s.active_turn_user_msg = Some(message.clone());
        }
        if let Err(err) = transport.write_json(message) {
            eprintln!("[Claude Native] Could not send a waiting message again: {err}");
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.unrecorded.forget(uuid);
            if own_turn && written == 0 {
                s.working = false;
                s.active_turn_user_msg = None;
            }
            break;
        }
        written += 1;
    }
    if written > 0 {
        println!("\r\n[Claude Native] Sent {written} message(s) again that the stopped Claude had not recorded.");
        let _ = std::io::stdout().flush();
    }
    written
}

#[cfg(test)]
#[path = "unrecorded_tests.rs"]
mod tests;
