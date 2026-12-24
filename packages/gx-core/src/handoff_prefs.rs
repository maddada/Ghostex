//! What Export remembers between opens, and what it makes of an older saved choice.
//!
//! CDXC:TranscriptExport 2026-12-23 DECISION:
//! User (Q2393): "i don't need this handoff interface to be shown i think. we need to just call it export and put it bit hidden in the menus. to actually switch between machines or switch agents it's all done from the machine picker pill or the model picker ui". So this remembers only what goes in the file: the Include switches, whether Include is open, and the History. Supersedes the card, agent and destination it also remembered (2026-10-31); kept from then: Include is "collapsed by default" and "default to all deselected except if user changes it then we remember".
//! A value saved before version 2 carries switches the old dialog defaulted on, written whenever anything changed, so they can't tell a choice from a default: everyone starts at the new default, and only a change from here on counts.
//!
//! CDXC:TranscriptExport 2026-11-03 DECISION:
//! User (Q1150 to Q1159): Include also holds the History: a "Whole conversation" switch, and under it, while it is off, a slider over the last 1, 2, 3, 5, 10, 20, 50 or 100 turns. It starts on the last 20 turns and is remembered like Include. A turn is the user's message and everything up to their next one; the computer cuts the file (`lastTurns`) and lists the older turns' messages. The Include heading says both, e.g. "Last 10 turns · Messages only", and the slider's hint says "10 of 120 turns · about 9k tokens (the whole is 87k)", a token being about four bytes of the file.
//!
//! SEE-ALSO: apps/desktop/src/app/window/export_transcript_modal.rs (the desktop's dialog),
//! apps/mobile/app/src/contract/handoff/handoff.ts (the phone's port, held to this by
//! `handoffFixture.json`).

use serde_json::{json, Value};

const PREFS_VERSION: u64 = 2;

/// What the conversation's file holds beyond its messages. All off until the user changes them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandoffInclude {
    pub commands: bool,
    pub patches: bool,
    pub reasoning: bool,
    /// Keep only each turn's user prompt and closing agent answer (omitting mid-turn chatter).
    pub final_answer_only: bool,
}

/// How much of the conversation the file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandoffHistory {
    /// The "Whole conversation" switch. Off, the file holds the last `turns` turns.
    pub all: bool,
    /// One of [`HANDOFF_HISTORY_STOPS`].
    pub turns: usize,
}

impl Default for HandoffHistory {
    fn default() -> Self {
        Self {
            all: false,
            turns: HANDOFF_HISTORY_DEFAULT_TURNS,
        }
    }
}

impl HandoffHistory {
    /// The computer's `lastTurns`: `None` for the whole conversation.
    pub fn last_turns(&self) -> Option<usize> {
        (!self.all).then_some(self.turns)
    }
}

/// The slider's stops.
pub const HANDOFF_HISTORY_STOPS: [usize; 8] = [1, 2, 3, 5, 10, 20, 50, 100];
pub const HANDOFF_HISTORY_DEFAULT_TURNS: usize = 20;

/// The stop nearest `turns`, the lower one on a tie.
pub fn handoff_history_stop(turns: usize) -> usize {
    HANDOFF_HISTORY_STOPS
        .into_iter()
        .min_by_key(|stop| stop.abs_diff(turns))
        .unwrap_or(HANDOFF_HISTORY_DEFAULT_TURNS)
}

/// The stop's index on the slider.
pub fn handoff_history_stop_index(turns: usize) -> usize {
    let stop = handoff_history_stop(turns);
    HANDOFF_HISTORY_STOPS
        .iter()
        .position(|candidate| *candidate == stop)
        .unwrap_or_default()
}

/// The slider's value and the Include heading's first half: "Last 20 turns", "Last turn",
/// "Whole conversation".
pub fn handoff_history_label(history: &HandoffHistory) -> String {
    match (history.all, history.turns) {
        (true, _) => "Whole conversation".to_string(),
        (false, 1) => "Last turn".to_string(),
        (false, turns) => format!("Last {turns} turns"),
    }
}

/// The Include heading: the history, then what the file holds beyond messages, e.g.
/// "Last 10 turns · Messages only".
pub fn handoff_include_summary(history: &HandoffHistory, include: &str) -> String {
    format!("{} · {include}", handoff_history_label(history))
}

/// About how many tokens `bytes` of the file are, as the hint writes them: "900", "9k", "87k",
/// "1.2M". A token is about four bytes.
pub fn handoff_tokens_text(bytes: usize) -> String {
    let tokens = bytes.div_ceil(4);
    if tokens < 1_000 {
        // Round to tens so it doesn't read as exact.
        return (tokens.div_ceil(10) * 10).max(10).to_string();
    }
    if tokens < 999_500 {
        return format!("{}k", (tokens + 500) / 1_000);
    }
    let tenths = (tokens + 50_000) / 100_000;
    if tenths % 10 == 0 {
        format!("{}M", tenths / 10)
    } else {
        format!("{}.{}M", tenths / 10, tenths % 10)
    }
}

/// The slider's hint, from the computer's count (`countSessionTranscriptTurns`): "10 of 120 turns ·
/// about 9k tokens (the whole is 87k)". `last_turns_bytes[i]` is the size of the last `i + 1` turns.
/// The whole conversation, or a stop past the conversation's turns, is all of it: "All 12 turns ·
/// about 9k tokens".
pub fn handoff_history_estimate(
    history: &HandoffHistory,
    turns: usize,
    whole_bytes: usize,
    last_turns_bytes: &[usize],
) -> String {
    let all_of_it = |turns: usize| match turns {
        1 => "The one turn".to_string(),
        turns => format!("All {turns} turns"),
    };
    if history.all || history.turns >= turns {
        return format!(
            "{} · about {} tokens",
            all_of_it(turns),
            handoff_tokens_text(whole_bytes)
        );
    }
    let kept = last_turns_bytes
        .get(history.turns.saturating_sub(1))
        .copied()
        .unwrap_or(whole_bytes);
    format!(
        "{} of {turns} turns · about {} tokens (the whole is {})",
        history.turns,
        handoff_tokens_text(kept),
        handoff_tokens_text(whole_bytes)
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HandoffPrefs {
    pub include: HandoffInclude,
    pub include_open: bool,
    pub history: HandoffHistory,
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool) == Some(true)
}

/// Reads a saved value, of this shape or an older one. Anything unreadable is the default.
pub fn parse_handoff_prefs(value: &Value) -> HandoffPrefs {
    if value.get("version").and_then(Value::as_u64) != Some(PREFS_VERSION) {
        return HandoffPrefs::default();
    }
    HandoffPrefs {
        include: HandoffInclude {
            commands: flag(value, "includeCommands"),
            patches: flag(value, "includePatches"),
            reasoning: flag(value, "includeReasoning"),
            final_answer_only: flag(value, "finalAnswerOnly"),
        },
        include_open: flag(value, "includeOpen"),
        // Saved before the slider: its default.
        history: HandoffHistory {
            all: flag(value, "historyAll"),
            turns: value
                .get("historyTurns")
                .and_then(Value::as_u64)
                .map_or(HANDOFF_HISTORY_DEFAULT_TURNS, |turns| {
                    handoff_history_stop(turns as usize)
                }),
        },
    }
}

/// The value to save, in this shape.
pub fn handoff_prefs_json(prefs: &HandoffPrefs) -> Value {
    let mut value = json!({
        "version": PREFS_VERSION,
        "includeCommands": prefs.include.commands,
        "includePatches": prefs.include.patches,
        "includeReasoning": prefs.include.reasoning,
        "includeOpen": prefs.include_open,
        "historyAll": prefs.history.all,
        "historyTurns": prefs.history.turns,
    });
    if prefs.include.final_answer_only {
        value["finalAnswerOnly"] = json!(true);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_nothing_saved_include_is_closed_and_off() {
        let prefs = parse_handoff_prefs(&Value::Null);
        assert_eq!(prefs, HandoffPrefs::default());
        assert!(!prefs.include_open);
        assert_eq!(prefs.include, HandoffInclude::default());
        assert!(!prefs.include.commands && !prefs.include.patches && !prefs.include.reasoning);
    }

    #[test]
    fn an_old_saved_value_starts_at_the_new_default() {
        // Exactly what the old dialog wrote, with its switches at its old defaults.
        let old = json!({
            "mode": "export",
            "includeCommands": true,
            "includePatches": true,
            "includeReasoning": false,
        });
        assert_eq!(parse_handoff_prefs(&old), HandoffPrefs::default());
    }

    #[test]
    fn a_value_with_the_handoffs_choices_keeps_what_goes_in_the_file() {
        let prefs = parse_handoff_prefs(&json!({
            "version": 2,
            "mode": "handoff",
            "agentId": "codex",
            "destination": {"machineId": "studio", "projectId": "acme"},
            "destinationOpen": true,
            "includeReasoning": true,
            "historyTurns": 5,
        }));
        assert!(prefs.include.reasoning);
        assert_eq!(prefs.history.turns, 5);
    }

    #[test]
    fn what_the_user_changes_comes_back() {
        let prefs = HandoffPrefs {
            include: HandoffInclude {
                commands: true,
                patches: false,
                reasoning: true,
                final_answer_only: false,
            },
            include_open: true,
            history: HandoffHistory {
                all: true,
                turns: 5,
            },
        };
        assert_eq!(parse_handoff_prefs(&handoff_prefs_json(&prefs)), prefs);
        // Switching a switch back off stays off, rather than reading as an old value.
        let cleared = HandoffPrefs::default();
        assert_eq!(parse_handoff_prefs(&handoff_prefs_json(&cleared)), cleared);
    }

    #[test]
    fn history_starts_on_the_last_20_turns_and_a_saved_number_snaps_to_a_stop() {
        assert_eq!(
            parse_handoff_prefs(&Value::Null).history,
            HandoffHistory {
                all: false,
                turns: 20
            }
        );
        // Saved before the slider existed.
        assert_eq!(
            parse_handoff_prefs(&json!({"version": 2, "includeCommands": true})).history,
            HandoffHistory::default()
        );
        let saved = |turns: u64| {
            parse_handoff_prefs(&json!({"version": 2, "historyTurns": turns}))
                .history
                .turns
        };
        assert_eq!(saved(50), 50);
        assert_eq!(saved(7), 5);
        assert_eq!(saved(4000), 100);
        assert_eq!(saved(0), 1);
        assert_eq!(HandoffHistory::default().last_turns(), Some(20));
        let whole = HandoffHistory {
            all: true,
            turns: 20,
        };
        assert_eq!(whole.last_turns(), None);
    }

    #[test]
    fn the_heading_and_the_hint_say_what_the_file_holds() {
        let last = |turns| HandoffHistory { all: false, turns };
        assert_eq!(
            handoff_include_summary(&last(10), "Messages only"),
            "Last 10 turns · Messages only"
        );
        assert_eq!(handoff_history_label(&last(1)), "Last turn");
        let whole = HandoffHistory {
            all: true,
            turns: 10,
        };
        assert_eq!(
            handoff_include_summary(&whole, "Reasoning"),
            "Whole conversation · Reasoning"
        );
        let mut sizes = vec![0; 120];
        sizes[9] = 36_000;
        assert_eq!(
            handoff_history_estimate(&last(10), 120, 348_000, &sizes),
            "10 of 120 turns · about 9k tokens (the whole is 87k)"
        );
        // More turns than the conversation has, or the switch on: all of it.
        assert_eq!(
            handoff_history_estimate(&last(20), 12, 36_000, &sizes[..12]),
            "All 12 turns · about 9k tokens"
        );
        assert_eq!(
            handoff_history_estimate(&whole, 1, 1_000, &[1_000]),
            "The one turn · about 250 tokens"
        );
        assert_eq!(handoff_tokens_text(7), "10");
        assert_eq!(handoff_tokens_text(4_000), "1k");
        assert_eq!(handoff_tokens_text(5_000_000), "1.3M");
        assert_eq!(handoff_tokens_text(8_000_000), "2M");
    }
}
