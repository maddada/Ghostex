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

/// The row of sounds being gathered, and what tells each of its sounds apart.
struct Held {
    row: ChatMessage,
    keys: Vec<String>,
}

/// Gives the sounds in the agent's rows rows of their own, each after the run of calls it came
/// from.
///
/// Codex writes one result up to twice (the call's item and its output), and an opened older turn
/// has the row gxserver split off beside the one it came from. So a sound shows once in a turn: at
/// its first place, with the block that knows the most about it. In a later turn the same file is
/// a new sound, which the agent may have written again.
pub(crate) fn lift_sounds(rows: Vec<ChatRow>) -> Vec<ChatRow> {
    if !rows.iter().any(|row| holds_sound(row)) {
        return rows;
    }
    let mut lifted: Vec<ChatRow> = Vec::with_capacity(rows.len() + 2);
    let mut shown: HashSet<String> = HashSet::new();
    let mut held: Option<Held> = None;
    fn flush(held: &mut Option<Held>, shown: &mut HashSet<String>, lifted: &mut Vec<ChatRow>) {
        if let Some(Held { row, keys }) = held.take() {
            shown.extend(keys);
            lifted.push(Arc::new(row));
        }
    }
    for row in rows {
        if row.role == ChatRole::User {
            flush(&mut held, &mut shown, &mut lifted);
            shown.clear();
            lifted.push(row);
            continue;
        }
        if !holds_sound(&row) {
            if !is_tool_only_message(&row) {
                flush(&mut held, &mut shown, &mut lifted);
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
                flush(&mut held, &mut shown, &mut lifted);
            }
            lifted.push(Arc::new(kept));
        }
        for sound in sounds {
            let key = sound_key(&row, &sound);
            if shown.contains(&key) {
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
                Held {
                    row: own,
                    keys: Vec::new(),
                }
            });
            match into.keys.iter().position(|held| *held == key) {
                Some(at) if knows(&sound) > knows(&into.row.blocks[at]) => {
                    into.row.blocks[at] = sound;
                }
                Some(_) => {}
                None => {
                    into.row.blocks.push(sound);
                    into.keys.push(key);
                }
            }
        }
    }
    flush(&mut held, &mut shown, &mut lifted);
    lifted
}

/// What makes two blocks the same sound: its file, or for one that failed the row it came from.
fn sound_key(row: &ChatMessage, block: &ChatBlock) -> String {
    match block {
        ChatBlock::SoundRef {
            path: Some(path), ..
        } => path.clone(),
        ChatBlock::SoundRef { failure, .. } => {
            let from = row.id.strip_suffix(SOUNDS_ID_SUFFIX).unwrap_or(&row.id);
            format!("{from}\n{}", failure.as_deref().unwrap_or_default())
        }
        _ => String::new(),
    }
}

fn on_share(path: Option<&str>) -> bool {
    path.is_some_and(sound_file::is_on_share)
}

/// How much a block knows of its sound: nothing more to come, on its way, or here.
fn knows(block: &ChatBlock) -> u8 {
    match block {
        ChatBlock::SoundRef { state: None, .. } => 2,
        ChatBlock::SoundRef {
            state: Some(state), ..
        } if state == "coming" => 1,
        _ => 0,
    }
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
            row(
                "longer",
                "user",
                json!([{ "type": "text", "text": "Longer, please." }]),
            ),
            row(
                "again",
                "tool",
                json!([{ "type": "tool-result", "output": "ok", "callId": "d" }, here]),
            ),
        ];
        let lifted = lift_sounds(rows);
        let ids: Vec<&str> = lifted.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "call",
                "out",
                "c:sounds",
                "words",
                "longer",
                "again",
                "again:sounds"
            ]
        );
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
