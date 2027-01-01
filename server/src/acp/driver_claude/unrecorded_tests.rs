use super::*;

/// A list with `texts` sent, as Claude would be given them, and their uuids.
fn sent(texts: &[&str]) -> (UnrecordedMessages, Vec<String>) {
    let mut unrecorded = UnrecordedMessages::default();
    let uuids = texts
        .iter()
        .map(|text| {
            let mut message =
                json!({ "type": "user", "message": { "role": "user", "content": text } });
            let uuid = unrecorded.sending(&mut message, text, None);
            assert_eq!(message["uuid"], uuid.as_str());
            uuid
        })
        .collect();
    (unrecorded, uuids)
}

fn recorded(unrecorded: &UnrecordedMessages, index: usize, rows: &[Value]) -> bool {
    let rows: String = rows.iter().map(|row| format!("{row}\n")).collect();
    records(&rows, &unrecorded.sent[index], &unrecorded.stamped)
}

#[test]
fn the_row_claude_writes_under_the_message_s_name_records_it() {
    let (list, uuids) = sent(&["fix the test"]);
    let row = json!({ "type": "user", "uuid": uuids[0], "message": { "content": "fix the test" } });
    assert!(recorded(&list, 0, &[row]));
    // Taken into a running turn (Claude Code 2.1.358).
    let folded = json!({ "type": "attachment", "uuid": "other",
        "attachment": { "type": "queued_command", "source_uuid": uuids[0] } });
    assert!(recorded(&list, 0, &[folded]));
}

#[test]
fn a_message_claude_only_holds_is_not_recorded() {
    let (list, uuids) = sent(&["fix the test"]);
    let queued = json!({ "type": "queue-operation", "operation": "enqueue", "commandUuid": uuids[0],
        "content": "fix the test" });
    let reply = json!({ "type": "assistant", "message": { "content": "fix the test" } });
    let tool = json!({ "type": "user", "isMeta": true, "message": { "content": "fix the test" } });
    assert!(!recorded(&list, 0, &[queued, reply, tool]));
}

#[test]
fn a_claude_that_keeps_no_names_is_matched_by_the_words() {
    let (list, _) = sent(&["fix  the\ntest"]);
    let row = json!({ "type": "user", "uuid": "its-own",
        "message": { "content": [{ "type": "text", "text": "fix the test" }] } });
    assert!(recorded(&list, 0, &[row]));
}

#[test]
fn the_same_words_sent_twice_are_two_messages() {
    let (list, uuids) = sent(&["continue", "continue"]);
    let first = json!({ "type": "user", "uuid": uuids[0], "message": { "content": "continue" } });
    assert!(recorded(&list, 0, std::slice::from_ref(&first)));
    assert!(!recorded(&list, 1, &[first]));
}

#[test]
fn commands_claude_runs_itself_are_never_listed() {
    let (list, uuids) = sent(&["/compact"]);
    assert_eq!(uuids.len(), 1);
    assert_eq!(list.count(), 0);
}

#[test]
fn a_forgotten_message_is_gone() {
    let (mut list, uuids) = sent(&["one", "two"]);
    list.forget(&uuids[0]);
    assert_eq!(list.count(), 1);
    assert_eq!(list.sent[0].text, "two");
    list.clear();
    assert_eq!(list.count(), 0);
}
