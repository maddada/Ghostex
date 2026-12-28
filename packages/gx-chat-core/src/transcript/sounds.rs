//! The sounds a chat plays: the ones agents' tools made or returned (`sound-ref` blocks,
//! server/src/session_chat_sounds.rs) and the sound files a message links.
//!
//! A tool's sound leaves the tool rows and stands in a row of its own right after that run of
//! calls, so it is never folded away with them; a linked file's player stands under the message
//! that links it.
//!
//! SEE-ALSO: apps/desktop/src/app/native_chat/sounds.rs and apps/mobile/app/src/components/sound/ draw a message's `sounds`; server/src/session_chat_history.rs splits an older turn's rows the same way ([`split_tool_sounds`]).

use std::collections::HashSet;
use std::sync::Arc;

use ghostex_gx_protocol::{sound_file, ChatBlock, ChatMessage, ChatRole};
use serde_json::{json, Value};

use crate::state::ChatRow;
use crate::transcript::tool_fold::is_tool_only_message;

/// What a row that holds only sounds adds to the id of the row they came from.
pub const SOUNDS_ID_SUFFIX: &str = ":sounds";

fn holds_sound(message: &ChatMessage) -> bool {
    message
        .blocks
        .iter()
        .any(|block| matches!(block, ChatBlock::SoundRef { .. }))
}

/// Gives the sounds in the agent's rows rows of their own, each after the run of calls it came
/// from.
///
/// Codex writes one result up to twice (the call's item and its output), so a file shows once: at
/// its first place, with the block that knows the most about it.
pub(crate) fn lift_sounds(rows: Vec<ChatRow>) -> Vec<ChatRow> {
    if !rows.iter().any(|row| holds_sound(row)) {
        return rows;
    }
    let mut lifted: Vec<ChatRow> = Vec::with_capacity(rows.len() + 2);
    let mut shown: HashSet<String> = HashSet::new();
    let mut held: Option<ChatMessage> = None;
    let mut flush = |held: &mut Option<ChatMessage>, lifted: &mut Vec<ChatRow>| {
        if let Some(row) = held.take() {
            shown.extend(row.blocks.iter().filter_map(sound_path).map(String::from));
            lifted.push(Arc::new(row));
        }
        shown.clone()
    };
    let mut earlier: HashSet<String> = HashSet::new();
    for row in rows {
        if row.role == ChatRole::User || !holds_sound(&row) {
            if row.role == ChatRole::User || !is_tool_only_message(&row) {
                earlier = flush(&mut held, &mut lifted);
            }
            lifted.push(row);
            continue;
        }
        let (sounds, rest): (Vec<ChatBlock>, Vec<ChatBlock>) = row
            .blocks
            .iter()
            .cloned()
            .partition(|block| matches!(block, ChatBlock::SoundRef { .. }));
        let own_row = rest.is_empty();
        if !own_row {
            let mut kept = (*row).clone();
            kept.blocks = rest;
            if !is_tool_only_message(&kept) {
                earlier = flush(&mut held, &mut lifted);
            }
            lifted.push(Arc::new(kept));
        }
        for sound in sounds {
            let path = sound_path(&sound).map(String::from);
            if path.as_deref().is_some_and(|path| earlier.contains(path)) {
                continue;
            }
            let into = held.get_or_insert_with(|| {
                let mut own = (*row).clone();
                own.blocks = Vec::new();
                if !own_row {
                    own.id = format!("{}{SOUNDS_ID_SUFFIX}", row.id);
                    own.role = ChatRole::Assistant;
                    own.deferred_work = None;
                }
                own
            });
            let same = path.as_ref().and_then(|path| {
                into.blocks
                    .iter_mut()
                    .find(|block| sound_path(block) == Some(path))
            });
            match same {
                Some(first) if knows_less(first, &sound) => *first = sound,
                Some(_) => {}
                None => into.blocks.push(sound),
            }
        }
    }
    flush(&mut held, &mut lifted);
    lifted
}

fn sound_path(block: &ChatBlock) -> Option<&str> {
    match block {
        ChatBlock::SoundRef { path, .. } => path.as_deref(),
        _ => None,
    }
}

fn on_share(path: Option<&str>) -> bool {
    path.is_some_and(sound_file::is_on_share)
}

/// Whether `first` still waits for the file `second` already has.
fn knows_less(first: &ChatBlock, second: &ChatBlock) -> bool {
    let waits = |block: &ChatBlock| matches!(block, ChatBlock::SoundRef { state: Some(_), .. });
    waits(first) && !waits(second)
}

/// A message's `sounds`: its own, then each sound file its text links that is not one of them.
///
/// `references` are the message's `markdownReferences`; a sound on the web stays a link.
pub(crate) fn message_sounds(
    blocks: &[ChatBlock],
    references: &[Value],
    links: bool,
) -> Vec<Value> {
    let mut sounds: Vec<Value> = blocks
        .iter()
        .filter_map(|block| match block {
            ChatBlock::SoundRef {
                path,
                name,
                length_ms,
                state,
                failure,
            } if !on_share(path.as_deref()) => Some(json!({
                "path": path,
                "name": name,
                "lengthMs": length_ms,
                "state": state,
                "failure": failure,
            })),
            _ => None,
        })
        .collect();
    if !links {
        return sounds;
    }
    for reference in references {
        // Only a file reference has a path; a comment on one is no link to it.
        let Some(path) = reference["path"]
            .as_str()
            .filter(|path| reference["kind"] != "comment" && sound_file::is_sound_path(path))
            .filter(|path| !on_share(Some(path)))
        else {
            continue;
        };
        if sounds.iter().any(|sound| sound["path"] == path) {
            continue;
        }
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        sounds.push(json!({
            "path": path,
            "name": file,
            "lengthMs": null,
            "state": null,
            "failure": null,
        }));
    }
    sounds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, role: &str, blocks: Value) -> ChatRow {
        Arc::new(
            serde_json::from_value(json!({
                "id": id, "role": role, "blocks": blocks, "source": "transcript", "timestamp": 1,
            }))
            .expect("a row"),
        )
    }

    /// A sound in a tool's result would fold away with it, or show twice (Codex writes the call's
    /// item before its output).
    #[test]
    fn a_tools_sound_is_shown_once_after_its_calls() {
        let coming = json!({ "type": "sound-ref", "path": "/s/rain.wav", "state": "coming" });
        let here = json!({ "type": "sound-ref", "path": "/s/rain.wav", "lengthMs": 7500 });
        let rows = vec![
            row(
                "call",
                "assistant",
                json!([{ "type": "tool-call", "name": "sound", "callId": "c" }]),
            ),
            row("c:sounds", "assistant", json!([coming])),
            row(
                "out",
                "tool",
                json!([{ "type": "tool-result", "output": "ok", "callId": "c" }, here]),
            ),
            row(
                "words",
                "assistant",
                json!([{ "type": "text", "text": "Here it is." }]),
            ),
        ];
        let lifted = lift_sounds(rows);
        let ids: Vec<&str> = lifted.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["call", "out", "c:sounds", "words"]);
        assert!(is_tool_only_message(&lifted[1]));
        assert!(matches!(
            &lifted[2].blocks[..],
            [ChatBlock::SoundRef {
                length_ms: Some(7500),
                state: None,
                ..
            }]
        ));
    }
}
