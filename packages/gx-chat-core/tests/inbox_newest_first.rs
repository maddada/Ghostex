//! Pings, Blocked, Review and Finished of a chat's Inbox are each newest first
//! (CDXC:Inbox 2027-01-01 in `extras/work_cards/dock.rs`).

use ghostex_gx_chat_core::extras::work_cards::dock;
use ghostex_gx_chat_core::jstime::parse_iso_millis_utc;
use ghostex_gx_chat_core::{ChatContext, ChatState};
use serde_json::{json, Value};

fn shown(state: &ChatState) -> Value {
    let now = parse_iso_millis_utc("2026-12-31T12:00:00Z").expect("a time") as f64;
    dock(
        state,
        &ChatContext {
            now_ms: now,
            ..Default::default()
        },
    )
}

fn titles(rows: &Value) -> Vec<&str> {
    (rows.as_array().into_iter().flatten())
        .filter_map(|row| row["title"].as_str())
        .collect()
}

fn todo(tag: &str, asked_at: &str) -> Value {
    json!({ "tag": tag, "title": tag, "open": true, "askedAt": asked_at, "answers": ["Yes", "No"] })
}

#[test]
fn pings_and_blocked_are_newest_first() {
    let mut state = ChatState::default();
    let mut reminder = todo("three days, a reminder", "2026-12-28T12:00:00Z");
    reminder["reminder"] = json!(true);
    state.session.needs_you = Some(json!({ "items": [
        todo("two days", "2026-12-29T12:00:00Z"),
        reminder,
        todo("an hour", "2026-12-31T11:00:00Z"),
        todo("five hours", "2026-12-31T07:00:00Z"),
    ] }));
    let blocked = |number: u64, title: &str, at: &str| {
        json!({
            "key": format!("work:{number}"), "ref": format!("W{number}"), "kind": "item",
            "title": title, "status": "blocked", "at": at, "asks": [], "threads": [], "history": [],
        })
    };
    *state.session.session_work =
        Some(json!({ "enabled": true, "work": { "threads": [], "items": [
        blocked(1, "blocked for three hours", "2026-12-31T09:00:00Z"),
        blocked(2, "blocked for two hours", "2026-12-31T10:00:00Z"),
    ] } }));
    let dock = shown(&state);
    let order = titles(&dock["rows"]);
    assert_eq!(
        order,
        [
            "an hour",
            "blocked for two hours",
            "blocked for three hours",
            "five hours",
            "two days",
            "three days, a reminder",
        ]
    );
    assert_eq!(
        titles(&dock["blocked"]["rows"]),
        ["blocked for two hours", "blocked for three hours"]
    );
}

#[test]
fn what_only_the_user_may_give_leads_and_is_newest_first() {
    let mut state = ChatState::default();
    let ask = |id: &str, at: i64| json!({ "id": id, "title": id, "createdAtMs": at });
    state.session.owner_asks = Some(json!([ask("older", 1_000), ask("newer", 2_000)]));
    let secret = |id: &str, at: i64| json!({ "id": id, "label": id, "status": "pending", "createdAtMs": at });
    state.session.secret_requests =
        Some(json!([secret("old key", 1_000), secret("new key", 2_000)]));
    state.session.needs_you = Some(json!({ "items": [todo("an hour", "2026-12-31T11:00:00Z")] }));
    assert_eq!(
        titles(&shown(&state)["rows"]),
        ["newer?", "older?", "new key", "old key", "an hour"]
    );
}

#[test]
fn review_and_finished_are_newest_first() {
    let mut state = ChatState::default();
    let note = |title: &str, sent_at: &str| json!({ "id": title, "title": title, "kind": "done", "sentAt": sent_at });
    let review = |title: &str, sent_at: &str| {
        let mut note = note(title, sent_at);
        note["review"] = json!("Try it");
        note["reviewWhy"] = json!("look");
        note
    };
    let mut merges = review("review, two days, merges", "2026-12-29T12:00:00Z");
    merges["awaitsMerge"] = json!(true);
    state.session.needs_you = Some(json!({ "items": [], "review": {}, "statuses": [
        note("done, two days", "2026-12-29T12:00:00Z"),
        merges,
        note("done, an hour", "2026-12-31T11:00:00Z"),
        review("review, five hours", "2026-12-31T07:00:00Z"),
        review("review, an hour", "2026-12-31T11:00:00Z"),
        note("done, five hours", "2026-12-31T07:00:00Z"),
    ] }));
    let dock = shown(&state);
    let section = |id: &str| {
        let sections = dock["statuses"]["sections"].as_array().expect("sections");
        let section = sections.iter().find(|section| section["id"] == id);
        section.expect("the section")["rows"].clone()
    };
    assert_eq!(
        titles(&section("review")),
        [
            "review, an hour",
            "review, five hours",
            "review, two days, merges"
        ]
    );
    assert_eq!(
        titles(&section("finished")),
        ["done, an hour", "done, five hours", "done, two days"]
    );
}
