//! A Claude session whose turn ended and that then compacted on its own while it sat idle.
//!
//! CDXC:Coordinators 2026-11-18 WHY:
//! Claude Code 2.1.326 compacts an idle session by itself shortly before its prompt cache expires (about 55 minutes after the turn ended, for a conversation over about 200k tokens) and writes `compact_boundary`, a compact summary, attachments, a `SessionStart:compact` hook row and the notice "Compacted while idle, before the prompt cache expired". On 2026-11-17 three finished coordinator threads (G9c10, G487s; quiet since the second their idle compaction ended) were read as working again and got "no new output from you for 8 minutes" nudges and heal-it reports, each nudge costing a turn. The compaction's hooks map to no activity (SessionStart source compact and an auto PostCompact stay unmapped in agent_hooks/event_mapping.rs) and its rows open no turn in the transcript, so the session's working came from outside the transcript: most likely the screen-owned compaction marker (`sessionChatCompactingDetectedAt`, session_chat_options/detector.rs), which a capture during the compaction sets and only a later whole capture clears, and nothing captures an idle session nobody watches. The stall watches therefore check the transcript itself: a turn that ended, then only an idle compaction after it, is a finished session, whatever its presented activity says. A compaction in the middle of a turn is not one: the turn's prompt is the newest turn row before its boundary.
//! SEE-ALSO: server/src/server/coordinator_runtime/ (thread state), server/src/server/session_stall_runtime.rs (`watched`).

use std::path::Path;

use serde_json::Value;

use crate::session_chat_history_facts::{history_facts, HistoryFacts, Newest, Window};

/// How far from the transcript's end the turn before the compaction may lie. An idle compaction
/// writes about 140 KB of rows (the summary and the re-announced skills, tools and files).
const REACH_BYTES: u64 = 512 * 1024;

/// CDXC:Coordinators 2026-12-27 WHY:
/// The stall watch asks this of every working session every few seconds, and read up to 512 KB of the transcript's end for it after each new row, 135 MB a minute with 40 working agents (issue #2587). The rows now tell it as `session_chat_history_facts` passes them.
#[derive(Clone, Default)]
pub(crate) struct IdleCompactionFacts {
    /// Whether the newest row that says so ended a turn.
    turn_over: Newest<bool>,
    /// What `turn_over` was at the newest compaction, while no turn followed that.
    compacted: Newest<bool>,
}

impl IdleCompactionFacts {
    pub(crate) fn row(&mut self, at: u64, row: &Value) {
        if crate::acp::claude_in_place_compaction::is_compaction_row(row) {
            return;
        }
        let text = |name: &str| row.get(name).and_then(Value::as_str).unwrap_or_default();
        match (text("type"), text("subtype")) {
            // Two compactions in a row with no turn between them are still idle.
            ("system", "compact_boundary") => self.compacted = self.turn_over,
            ("system", "turn_duration" | "stop_hook_summary") => self.turn_over.set(at, true),
            ("assistant", _) => {
                self.compacted.clear();
                let ended = matches!(
                    row.pointer("/message/stop_reason").and_then(Value::as_str),
                    Some("end_turn" | "stop_sequence" | "max_tokens")
                );
                self.turn_over.set(at, ended);
            }
            // A prompt or a tool's result: a turn after the compaction, or the one it compacted in
            // the middle of. Rows Claude added itself are neither.
            ("user", _) if !is_injected(row) => {
                self.compacted.clear();
                self.turn_over.set(at, false);
            }
            _ => {}
        }
    }

    fn answer(&self, window: Window) -> bool {
        self.compacted
            .get(window.last(REACH_BYTES))
            .copied()
            .unwrap_or(false)
    }
}

fn is_injected(row: &Value) -> bool {
    ["isMeta", "isVisibleInTranscriptOnly"]
        .iter()
        .any(|name| row.get(*name) == Some(&Value::Bool(true)))
}

/// BLOCKING (a `stat`, and a read of the rows added since the last look).
/// Whether a Claude session's transcript ends with a finished turn followed only by a compaction
/// Claude ran while it sat idle.
pub fn idle_compacted_after_turn_end(session: &Value) -> bool {
    let mut path = super::delivery::ThreadTranscriptPath::default();
    let agent = super::delivery::resolve_thread_transcript_local(session, &mut path);
    if agent != Some(crate::session_chat::SessionChatTranscriptAgent::Claude) {
        return false;
    }
    path.file()
        .is_some_and(transcript_ends_with_idle_compaction)
}

/// The same answer for a transcript file.
pub(crate) fn transcript_ends_with_idle_compaction(path: &Path) -> bool {
    history_facts(path, |facts: &HistoryFacts, window| {
        facts.compaction.answer(window)
    })
    .unwrap_or(false)
}
