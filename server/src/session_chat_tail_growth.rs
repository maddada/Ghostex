//! A transcript's newest rows, kept up to date by reading only the rows the agent added.
//!
//! CDXC:SessionChat 2026-12-27 WHY:
//! A dozen readers ask for a working chat's newest rows after every row it writes (the coordinator's look at each worker, the Workers row, the stall watch, the queue, the question check), and a kept page (session_chat_tail_cache.rs) only answered while the file did not change. In real Claude histories a tool result takes 92 KB on average, so each look read and parsed megabytes of rows it had read seconds before: 5,300 MB a minute with 40 working agents whose histories grew by 4 MB a minute (2026-12-27). A kept page now takes in the added rows and lets its oldest go. It only does so where the added rows cannot change the ones before them: a prompt that hangs off anything but the last row can retract a branch, a queue row can take back a waiting message, a leaf marker can move the end, so those, another file at the path, a file that shrank or whose bytes before the added rows changed, a last row without its line end and more than `MOST_BYTES` at once all read the page from the file again, as before.
//! Codex, Pi and CommandCode pages are always read whole: a Codex page joins thoughts and counts tokens over its rows, the other two are trees read from their root.

use std::{fs::File, path::Path};

use serde_json::Value;

use crate::{
    session_chat::{
        decode_lifecycle_with_record, decode_line_with_record, extract_lineage_with_record,
        read_exact_at, session_chat_lifecycle_decoder, session_chat_line_decoder_with_pictures,
        session_chat_lineage_extractor, transcript_fallback_id, DecodePictures, SessionChatBlock,
        SessionChatMessage, SessionChatTranscriptAgent, TranscriptTimestampFloor,
        MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES,
    },
    session_chat_branch::{transcript_message_is_branch_prompt, NewestRow},
    session_chat_tail::SessionChatTailPage,
};

/// The most added at once that is read on; more than this and the page itself is the shorter read.
const MOST_BYTES: u64 = 8 * 1024 * 1024;
/// Bytes before the added rows that must still be the same.
const SEAM_BYTES: u64 = 256;

/// What a page needs to take in the rows its file gained.
#[derive(Clone, Debug)]
pub(crate) struct TailGrowth {
    /// The page's last bytes in the file.
    seam: Vec<u8>,
    floor: TranscriptTimestampFloor,
    /// The last row of the file's tree, for agents whose rows form one.
    newest_row: Option<NewestRow>,
}

impl TailGrowth {
    /// For a page that ends at `end`, the end of `file`.
    pub(crate) fn at(
        file: &File,
        end: u64,
        floor: &TranscriptTimestampFloor,
        newest_row: Option<&NewestRow>,
    ) -> Option<Self> {
        let start = end.saturating_sub(SEAM_BYTES);
        let mut seam = vec![0; (end - start) as usize];
        read_exact_at(file, &mut seam, start).ok()?;
        Some(Self {
            seam,
            floor: *floor,
            newest_row: newest_row.cloned(),
        })
    }
}

/// BLOCKING (a read of the added rows). `page`, which ended at `from`, as the newest `limit` rows
/// of the file at `path` up to `to`; `None` when it has to be read from the file.
#[allow(clippy::too_many_arguments)]
pub(crate) fn grown_page(
    agent: SessionChatTranscriptAgent,
    path: &Path,
    page: &SessionChatTailPage,
    growth: &TailGrowth,
    limit: usize,
    from: u64,
    to: u64,
    pictures: DecodePictures,
) -> Option<(SessionChatTailPage, TailGrowth)> {
    let SessionChatTailPage::Page {
        codex_stats,
        messages,
        lifecycle,
        has_more,
        ..
    } = page
    else {
        return None;
    };
    if messages.is_empty() || to - from > MOST_BYTES {
        return None;
    }
    let seam = growth.seam.len();
    let mut bytes = vec![0; seam + (to - from) as usize];
    let file = File::open(path).ok()?;
    read_exact_at(&file, &mut bytes, from - seam as u64).ok()?;
    if !bytes.starts_with(&growth.seam) || bytes.last() != Some(&b'\n') {
        return None;
    }

    let decode = session_chat_line_decoder_with_pictures(agent, pictures);
    let decode_lifecycle = session_chat_lifecycle_decoder(agent);
    let lineage = session_chat_lineage_extractor(agent);
    let mut floor = growth.floor;
    let mut newest_row = growth.newest_row.clone();
    let mut lifecycle = lifecycle.clone();
    let mut added: Vec<SessionChatMessage> = Vec::new();
    let mut next = from;
    for line in bytes[seam..].split_inclusive(|byte| *byte == b'\n') {
        let at = next;
        next += line.len() as u64;
        let line = &line[..line.len() - 1];
        if line.len() > MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES {
            continue;
        }
        let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
        let Ok(parsed) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let record = parsed.as_object();
        let fallback_id = transcript_fallback_id(path, at);
        let state = decode_lifecycle.and_then(|decode_lifecycle| match record {
            Some(record) => {
                decode_lifecycle_with_record(decode_lifecycle, &line, record, &fallback_id)
            }
            None => decode_lifecycle(&line, &fallback_id),
        });
        if state.is_some() {
            lifecycle = state;
        }
        let message = match record {
            Some(record) => decode_line_with_record(decode, &line, record, &fallback_id),
            None => decode(&line, &fallback_id),
        };
        let place = lineage.and_then(|extract| match record {
            Some(record) => extract_lineage_with_record(extract, &line, record, &fallback_id),
            None => extract(&line, &fallback_id),
        });
        if let Some(place) = place {
            let moves_the_queue = place.queue.is_some() || !place.delivered_queue_keys.is_empty();
            let may_retract = transcript_message_is_branch_prompt(message.as_ref())
                && !newest_row
                    .as_ref()
                    .is_some_and(|row| row.is_continued_by(&place));
            if moves_the_queue || place.leaf_marker.is_some() || may_retract {
                return None;
            }
            match newest_row.as_mut() {
                Some(newest) => newest.advance(&place, message.is_some()),
                None => newest_row = Some(NewestRow::of(&place, message.is_some())),
            }
        }
        if message.as_ref().is_some_and(|message| message.queued) {
            return None;
        }
        if let Some(mut message) = message {
            message.byte_offset = Some(at);
            floor.stamp(&mut message);
            added.push(message);
        }
    }

    let gone = (messages.len() + added.len()).saturating_sub(limit);
    let gone_added = gone.saturating_sub(messages.len());
    let messages: Vec<SessionChatMessage> = messages
        .iter()
        .skip(gone)
        .cloned()
        .chain(added.into_iter().skip(gone_added))
        .collect();
    let before_offset = messages.first()?.byte_offset?;
    let seam = bytes[bytes.len().saturating_sub(SEAM_BYTES as usize)..].to_vec();
    Some((
        SessionChatTailPage::Page {
            codex_stats: codex_stats.clone(),
            messages,
            lifecycle,
            has_more: *has_more || gone > 0,
            before_offset,
        },
        TailGrowth {
            seam,
            floor,
            newest_row,
        },
    ))
}

/// About the memory a page's rows take, for the budgets of the kept pages. A row is often far
/// smaller than its line in the file, which repeats a tool's output and holds what no chat shows.
pub(crate) fn page_bytes(page: &SessionChatTailPage) -> u64 {
    fn value_bytes(value: &Value) -> usize {
        std::mem::size_of::<Value>()
            + match value {
                Value::String(text) => text.len(),
                Value::Array(items) => items.iter().map(value_bytes).sum(),
                Value::Object(fields) => fields
                    .iter()
                    .map(|(key, value)| key.len() + 32 + value_bytes(value))
                    .sum(),
                _ => 0,
            }
    }
    let SessionChatTailPage::Page { messages, .. } = page else {
        return 0;
    };
    let block_bytes = |block: &SessionChatBlock| match block {
        SessionChatBlock::Text { text } => text.len(),
        SessionChatBlock::ToolCall { input, .. } => value_bytes(input),
        SessionChatBlock::ToolResult { output, patch, .. } => {
            let patched = patch.iter().flat_map(|patch| &patch.hunks);
            let lines = patched.flat_map(|hunk| &hunk.lines);
            output.len()
                + lines
                    .map(|line| std::mem::size_of::<String>() + line.len())
                    .sum::<usize>()
        }
        SessionChatBlock::ImageRef { path, url, alt } => [path, url, alt]
            .into_iter()
            .flatten()
            .map(String::len)
            .sum(),
        SessionChatBlock::SoundRef {
            path,
            name,
            failure,
            ..
        } => [path, name, failure]
            .into_iter()
            .flatten()
            .map(String::len)
            .sum(),
    };
    messages
        .iter()
        .map(|message| {
            std::mem::size_of::<SessionChatMessage>()
                + message
                    .blocks
                    .iter()
                    .map(|block| std::mem::size_of::<SessionChatBlock>() + block_bytes(block))
                    .sum::<usize>()
        })
        .sum::<usize>() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat::session_chat_line_decoder;
    use crate::session_chat_tail::{
        read_session_chat_tail_page, read_session_chat_transcript_tail_file,
    };
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn grown_page_survives_turn_duration_and_still_catches_real_rewind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("claude-growth.jsonl");
        let write_turn = |f: &mut File,
                          u: &str,
                          parent: Option<&str>,
                          a: &str,
                          td: &str,
                          text: &str| {
            let u_row = json!({
                "type": "user",
                "uuid": u,
                "parentUuid": parent,
                "timestamp": "2026-12-28T10:00:00.000Z",
                "message": {"role": "user", "content": text},
            });
            let a_row = json!({
                "type": "assistant",
                "uuid": a,
                "parentUuid": u,
                "timestamp": "2026-12-28T10:00:01.000Z",
                "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": format!("reply {text}")}]},
            });
            let td_row = json!({
                "type": "system",
                "subtype": "turn_duration",
                "uuid": td,
                "parentUuid": a,
                "timestamp": "2026-12-28T10:00:02.000Z",
                "durationMs": 400,
            });
            writeln!(f, "{u_row}\n{a_row}\n{td_row}").unwrap();
        };

        {
            let mut f = File::create(&path).unwrap();
            write_turn(&mut f, "u1", None, "a1", "td1", "turn one");
            write_turn(&mut f, "u2", Some("a1"), "a2", "td2", "turn two");
        }
        let agent = SessionChatTranscriptAgent::Claude;
        let initial = read_session_chat_transcript_tail_file(
            &path,
            2,
            session_chat_line_decoder(agent),
            true,
            None,
            session_chat_lifecycle_decoder(agent),
            session_chat_lineage_extractor(agent),
        )
        .unwrap();
        let growth1 = initial.growth.expect("initial TailGrowth");
        let from1 = initial.consumed_to;
        let page1 = SessionChatTailPage::Page {
            codex_stats: None,
            messages: initial.messages,
            lifecycle: initial.lifecycle,
            has_more: initial.has_more,
            before_offset: initial.before_offset,
        };

        // Append turn 3 whose prompt hangs off `a2` (past `td2`): `grown_page` must succeed
        // incrementally with zero dependency on global cache/rewind state.
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            write_turn(&mut f, "u3", Some("a2"), "a3", "td3", "turn three");
        }
        let to2 = std::fs::metadata(&path).unwrap().len();
        let (page2, growth2) = grown_page(
            agent,
            &path,
            &page1,
            &growth1,
            2,
            from1,
            to2,
            DecodePictures::Skip,
        )
        .expect("linear append after turn_duration must grow in-place");
        let SessionChatTailPage::Page { messages, .. } = &page2 else {
            panic!("expected Page");
        };
        assert_eq!(messages.len(), 2);
        let grown_texts: Vec<&str> = messages
            .iter()
            .filter_map(|m| {
                m.blocks.iter().find_map(|b| match b {
                    SessionChatBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
            })
            .collect();
        assert_eq!(grown_texts, vec!["turn three", "reply turn three"]);

        // Now append a real rewind prompt hanging off `a1` (retracting u2/a2/u3/a3):
        // `grown_page` must return `None` so full branch retraction runs and drops u2/u3!
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            write_turn(
                &mut f,
                "u2-new",
                Some("a1"),
                "a2-new",
                "td2-new",
                "rewound branch",
            );
        }
        let to3 = std::fs::metadata(&path).unwrap().len();
        assert!(
            grown_page(
                agent,
                &path,
                &page2,
                &growth2,
                2,
                to2,
                to3,
                DecodePictures::Skip,
            )
            .is_none(),
            "real rewind must bail out of grown_page"
        );
        let live3 = read_session_chat_tail_page(agent, &path, 10, None).unwrap();
        let SessionChatTailPage::Page { messages, .. } = &*live3 else {
            panic!("expected page");
        };
        let texts: Vec<&str> = messages
            .iter()
            .filter_map(|m| {
                m.blocks.iter().find_map(|b| match b {
                    SessionChatBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
            })
            .collect();
        assert!(texts.contains(&"turn one"), "{texts:?}");
        assert!(texts.contains(&"rewound branch"), "{texts:?}");
        assert!(!texts.contains(&"turn two"), "{texts:?}");
        assert!(!texts.contains(&"turn three"), "{texts:?}");
    }
}
