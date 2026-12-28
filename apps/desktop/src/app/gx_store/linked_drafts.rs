//! Unsent text written on a computer's link, brought to the saved computer it is.
//!
//! CDXC:RemoteMachines 2026-12-28 WHY:
//! While a saved computer's own connection was down, Ghostex up to 15.0 showed it a second time over its link (the DECISION in linked.rs), and what the user typed there was stored under the link's id. The computer shows once now, under its saved id, so that text would never be seen again. It moves once, at start, before a chat reads it. Text the saved computer already holds stays, and then the other stays where it is.

use serde_json::Value;

use super::records_storage::{
    RecordRead, RecordStore, RecordWrite, read_record_raw, remove_record, scan_record_raw,
    write_record,
};

const MIB: i64 = 1024 * 1024;

/// As the chat's own doors bound them (gx_chat/storage.rs `protected_disk`).
const fn store(id: &'static str) -> RecordStore {
    RecordStore {
        id,
        version: 1,
        max_entry_bytes: 2 * MIB,
        max_bytes: 32 * MIB,
        max_entries: 50_000,
        max_age_ms: None,
    }
}

/// What the user typed, and where a chat's key starts in each store's keys. `unsend` holds the
/// messages that left the box and aren't delivered, also the ones marked not sent.
const TYPED: [(RecordStore, &str); 3] = [
    (store("drafts"), "ghostex.sessionChat.draft."),
    (store("unsend"), "ghostex.sessionChat.unsend."),
    (
        store("questionDrafts"),
        "ghostex.sessionChat.questionDraft.[\"",
    ),
];

/// The key of the same chat under the saved computer, for a key written over a link.
fn saved_key(key: &str, start: &str, saved: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let link = format!("{start}remote-{}", super::linked::PREFIX);
    let (sid, chat) = key.strip_prefix(link.as_str())?.split_once(':')?;
    Some(format!("{start}remote-{}:{chat}", saved(sid)?))
}

/// A record with nothing in it, which is what a sent or cleared draft can leave.
fn is_blank(raw: &str) -> bool {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Array(messages)) => messages.is_empty(),
        Ok(draft) => draft["text"]
            .as_str()
            .is_some_and(|text| text.trim().is_empty()),
        Err(_) => false,
    }
}

pub(super) fn move_to_saved_computers(now_ms: i64) {
    for (store, start) in TYPED {
        let link = format!("{start}remote-{}", super::linked::PREFIX);
        let Ok(typed) = scan_record_raw(store, &link, now_ms) else {
            continue;
        };
        for (key, raw) in typed {
            let Some(to) = saved_key(&key, start, &super::saved_machine_shown) else {
                continue;
            };
            let free = match read_record_raw(store, &to, now_ms) {
                Ok(RecordRead::Payload(held)) => is_blank(&held),
                Ok(_) => true,
                Err(_) => false,
            };
            if free
                && !is_blank(&raw)
                && matches!(
                    write_record(store, &to, &raw, now_ms),
                    Ok(RecordWrite::Stored | RecordWrite::Unchanged)
                )
            {
                let _ = remove_record(&key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_saved_computers_link_key_moves() {
        let saved = |sid: &str| (sid == "S1").then(|| "remote-arch".to_owned());
        let draft = TYPED[0].1;
        assert_eq!(
            saved_key(
                &format!("{draft}remote-remote-link-S1:P1:G1"),
                draft,
                &saved
            )
            .as_deref(),
            Some("ghostex.sessionChat.draft.remote-remote-arch:P1:G1")
        );
        let unsent = TYPED[1].1;
        assert_eq!(
            saved_key(
                &format!("{unsent}remote-remote-link-S1:P1:G1"),
                unsent,
                &saved
            )
            .as_deref(),
            Some("ghostex.sessionChat.unsend.remote-remote-arch:P1:G1")
        );
        let question = TYPED[2].1;
        assert_eq!(
            saved_key(
                &format!("{question}remote-remote-link-S1:P1:G1\",\"async\"]"),
                question,
                &saved
            )
            .as_deref(),
            Some("ghostex.sessionChat.questionDraft.[\"remote-remote-arch:P1:G1\",\"async\"]")
        );
        for other in [
            "remote-remote-link-S2:P1:G1",
            "remote-remote-arch:P1:G1",
            "P1:G1",
        ] {
            assert_eq!(saved_key(&format!("{draft}{other}"), draft, &saved), None);
        }
        assert!(is_blank(r#"{"text":" "}"#) && !is_blank(r#"{"text":"hi"}"#));
        assert!(is_blank("[]") && !is_blank(r#"[{"text":"hi"}]"#));
    }
}
