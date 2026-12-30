//! A Live page that asks waits in the Inbox's Pings until it is answered, whoever published it and
//! however often it is opened, also when its questions were written without Q tags.

use super::*;

const PAGE: &str = "<!doctype html><title>Warnings</title><gx-questions>\
    <gx-question name=\"max\" title=\"Dim them right away?\"><gx-choice value=\"fix\">Fix</gx-choice><gx-choice value=\"leave\">Leave</gx-choice></gx-question>\
    <gx-question name=\"arch\" title=\"How should Update work?\"><gx-choice value=\"fix\">Fix</gx-choice><gx-choice value=\"leave\">Leave</gx-choice></gx-question>\
    </gx-questions>";

/// One question has a tag its author wrote, the other none.
const PARTLY_TAGGED: &str = "<!doctype html><title>Warnings</title><gx-questions>\
    <gx-question name=\"arch\" title=\"How should Update work?\"><gx-choice value=\"fix\">Fix</gx-choice></gx-question>\
    <gx-question tag=\"Q1\" name=\"max\" title=\"Dim them right away?\"><gx-choice value=\"fix\">Fix</gx-choice></gx-question>\
    </gx-questions>";

/// A page that asks through a script of its own, with no question kit.
const OWN_SCRIPT: &str = "<!doctype html><title>Pick</title><button \
    onclick=\"ghostex.submit({ pick: 1 })\">One</button>";

/// A running Claude chat in a project at `path`.
fn chat_session(repository: &DomainRepository<'_>, path: &std::path::Path) -> Value {
    let project = repository
        .create_project(
            json!({ "name": "Pages", "path": path })
                .as_object()
                .expect("project params"),
        )
        .expect("project");
    repository
        .create_session(
            json!({
                "projectId": project["projectId"], "kind": "agent", "agentId": "claude",
                "title": "Coordinator", "lifecycleState": "running",
                "runtimeSettings": { "agentName": "claude" },
            })
            .as_object()
            .expect("session params"),
            false,
        )
        .expect("session")
}

async fn call(state: &Arc<AppState>, endpoint: &'static str, params: Value) -> RoutedResponse {
    route_http(
        state.clone(),
        rpc_request(endpoint, &state.auth_token, json!({ "params": params })),
        format!("request-{endpoint}"),
    )
    .await
}

/// What a page published by a chat reads as after the user opened it: its question
/// tags, its index entry, and how many questions the chat's pink dot counts.
async fn opened_page(html: &str, v2_coordinator: bool) -> (Vec<String>, Value, usize) {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let session = chat_session(&repository, temp.path());
    let project_id = session["projectId"].as_str().expect("projectId");
    let session_id = session["sessionId"].as_str().expect("sessionId");
    if v2_coordinator {
        let key = (project_id.to_string(), session_id.to_string());
        crate::coordinators::insert_coordinator(&db, project_id, session_id, "", "")
            .expect("coordinator");
        crate::coordinators::mark_coordinator_v2(&db, &key).expect("v2");
    }
    let call = |endpoint: &'static str, params: Value| call(&state, endpoint, params);
    let published = call(
        "/api/publishVisualPage",
        json!({
            "title": "What to do about each warning", "html": html,
            "sessionRef": crate::ids::create_global_session_ref(&server_id, project_id, session_id),
        }),
    )
    .await;
    assert_eq!(published.response.status(), StatusCode::OK);
    let page_id =
        crate::session_chat_open_questions::read_published_page_ids(&db, project_id, session_id)
            .pop()
            .expect("the published page");
    // Past the grace a page of an idle chat waits before it is listed without being pasted.
    tokio::time::sleep(std::time::Duration::from_millis(2_300)).await;
    // The user opens it (what an older phone still sends for a page without tags).
    let opened = call(
        "/api/answerSessionChatPrompt",
        json!({
            "projectId": project_id, "sessionId": session_id,
            "kind": "pageOpened", "questionId": page_id,
        }),
    )
    .await;
    assert_eq!(opened.response.status(), StatusCode::OK);
    crate::session_chat_open_questions::refresh(&state, project_id, session_id, None);
    let tags = crate::visual_pages::published_page_summary(
        &state.paths.root_dir,
        &page_id,
        project_id,
        session_id,
    )
    .expect("summary")
    .tags;
    let entry = crate::session_chat_resources::read_entries(&db, project_id, session_id)
        .into_iter()
        .find(|entry| entry.id == page_id)
        .expect("the page's index entry");
    assert!(!entry.seen_only(), "a page that asks is no status");
    let session = repository
        .get_session(project_id, session_id)
        .expect("session read")
        .expect("session");
    (
        tags,
        serde_json::to_value(&entry).expect("entry"),
        crate::session_chat_open_questions::open_question_count(&session),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_v2_coordinators_own_page_gets_tags_and_waits_after_it_is_opened() {
    let (tags, entry, count) = opened_page(PAGE, true).await;
    assert_eq!(tags.len(), 2, "both questions got a Q tag: {tags:?}");
    assert!(tags.iter().all(|tag| tag.starts_with('Q')));
    assert_eq!(entry["status"], "waiting");
    assert_eq!(entry.get("untaggedQuestions"), None);
    assert_eq!(count, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_without_tags_waits_after_it_is_opened() {
    let (tags, entry, count) = opened_page(PAGE, false).await;
    assert!(tags.is_empty());
    assert_eq!(entry["status"], "waiting");
    assert_eq!(entry["untaggedQuestions"], true);
    assert_eq!(count, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_tag_is_never_one_the_page_already_has() {
    let (tags, _, count) = opened_page(PARTLY_TAGGED, true).await;
    assert_eq!(tags, ["Q2", "Q1"]);
    assert_eq!(count, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_that_sends_answers_of_its_own_waits_after_it_is_opened() {
    let (tags, entry, count) = opened_page(OWN_SCRIPT, false).await;
    assert!(tags.is_empty());
    assert_eq!(entry["status"], "waiting");
    assert_eq!(entry["untaggedQuestions"], true);
    assert_eq!(count, 1);
}

/// A page published from standard input records no file. When the same page is published again, only
/// the newest copy waits, and once that one is answered the older one stops waiting too
/// (2026-12-24: "Weekly Churn", published twice in 14 seconds). A page that only shares the title
/// keeps waiting, and so does a copy that holds answers not sent yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_published_again_with_the_same_content_waits_once() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let session = chat_session(&repository, temp.path());
    let project_id = session["projectId"].as_str().expect("projectId");
    let session_id = session["sessionId"].as_str().expect("sessionId");
    let mut ids = Vec::new();
    for html in [PAGE, OWN_SCRIPT, PAGE, PAGE] {
        let published = call(
            &state,
            "/api/publishVisualPage",
            json!({
                "title": "Weekly churn", "html": html,
                "sessionRef": crate::ids::create_global_session_ref(&server_id, project_id, session_id),
            }),
        )
        .await;
        assert_eq!(published.response.status(), StatusCode::OK);
        ids.push(
            crate::session_chat_open_questions::read_published_page_ids(
                &db, project_id, session_id,
            )
            .pop()
            .expect("the published page"),
        );
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let edit = |id: &str, key: &str, value: Value| {
        let path = state
            .paths
            .root_dir
            .join("visual-pages")
            .join(format!("{id}.json"));
        let mut record: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("record")).expect("json");
        record[key] = value;
        std::fs::write(&path, record.to_string()).expect("write");
    };
    // The first copy holds the user's unsent pick.
    edit(&ids[0], "draft", json!({ "kit": { "max": "fix" } }));
    let statuses = || {
        crate::session_chat_open_questions::refresh(&state, project_id, session_id, None);
        let entries = crate::session_chat_resources::read_entries(&db, project_id, session_id);
        ids.iter()
            .map(|id| {
                entries
                    .iter()
                    .find(|entry| &entry.id == id)
                    .map(|entry| entry.status.clone())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
    };
    tokio::time::sleep(std::time::Duration::from_millis(2_300)).await;
    assert_eq!(statuses(), ["waiting", "waiting", "withdrawn", "waiting"]);
    edit(&ids[3], "answeredAt", json!("2026-12-24T02:41:44.703Z"));
    edit(&ids[3], "answers", json!({ "max": "fix" }));
    assert_eq!(statuses(), ["waiting", "waiting", "withdrawn", "answered"]);
    // Also after the answered copy left the published list.
    assert_eq!(statuses(), ["waiting", "waiting", "withdrawn", "answered"]);

    // A page pasted in a reply gets a newer `at_ms` in the resource index than its `createdAt`;
    // it must never be treated as its own newer copy or drop its tags from the published cache.
    let pasted_resp = call(
        &state,
        "/api/publishVisualPage",
        json!({
            "title": "Pasted once", "html": PARTLY_TAGGED,
            "sessionRef": crate::ids::create_global_session_ref(&server_id, project_id, session_id),
        }),
    )
    .await;
    assert_eq!(pasted_resp.response.status(), StatusCode::OK);
    let pasted_id =
        crate::session_chat_open_questions::read_published_page_ids(&db, project_id, session_id)
            .pop()
            .expect("the pasted page");
    let pasted_entry_in = ghostex_gx_chat_core::questions::resource_index::ResourceEntry {
        id: pasted_id.clone(),
        kind: "page".to_string(),
        title: "Pasted once".to_string(),
        tags: vec!["Q1".to_string()],
        at_ms: Some(chrono::Utc::now().timestamp_millis() + 60_000),
        status: "waiting".to_string(),
        url: Some(format!("http://127.0.0.1/visual/{pasted_id}")),
        ..Default::default()
    };
    crate::session_chat_resources::store(
        &state,
        &db,
        project_id,
        session_id,
        &mut None,
        vec![pasted_entry_in],
    );
    crate::session_chat_open_questions::refresh(&state, project_id, session_id, None);
    let pasted_entry = crate::session_chat_resources::read_entries(&db, project_id, session_id)
        .into_iter()
        .find(|entry| entry.id == pasted_id)
        .expect("pasted page entry");
    assert_eq!(pasted_entry.status, "waiting");
    assert_eq!(
        crate::session_chat_open_questions::cached_published_page_tags(project_id, session_id)
            .get("Q1"),
        Some(&false),
        "pasted page must keep its tags in published_tags_cache"
    );
    assert!(crate::visual_pages::same_page_content(
        &state.paths.root_dir,
        &pasted_id,
        &pasted_id
    ));
}

/// A page about a pull request leaves Pings once it merged, says why, stays answerable, and is left
/// alone after the user brings it back. One with a pick not sent never leaves.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_leaves_pings_when_its_pull_request_merged() {
    const MERGE: &str = "<!doctype html><title>Fix</title>\
        <a href=\"https://github.com/maddada/Ghostex/pull/1730\">PR #1730</a><gx-questions>\
        <gx-question name=\"merge\" title=\"Merge this fix?\"><gx-choice value=\"yes\">Yes</gx-choice><gx-choice value=\"no\">No</gx-choice></gx-question>\
        </gx-questions>";
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let session = chat_session(&repository, temp.path());
    let project_id = session["projectId"].as_str().expect("projectId");
    let session_id = session["sessionId"].as_str().expect("sessionId");
    let mut ids = Vec::new();
    for title in ["Merged fix", "Picked and not sent"] {
        let published = call(
            &state,
            "/api/publishVisualPage",
            json!({
                "title": title, "html": MERGE,
                "sessionRef": crate::ids::create_global_session_ref(&server_id, project_id, session_id),
            }),
        )
        .await;
        assert_eq!(published.response.status(), StatusCode::OK);
        ids.push(
            crate::session_chat_open_questions::read_published_page_ids(
                &db, project_id, session_id,
            )
            .pop()
            .expect("the published page"),
        );
    }
    let picked = state
        .paths
        .root_dir
        .join("visual-pages")
        .join(format!("{}.json", ids[1]));
    let mut record: Value =
        serde_json::from_slice(&std::fs::read(&picked).expect("record")).expect("json");
    record["draft"] = json!({ "picks": { "merge": "no" }, "fields": { "merge": "no" } });
    std::fs::write(&picked, record.to_string()).expect("write");
    // Past the grace a page of an idle chat waits before it is listed without being pasted.
    tokio::time::sleep(std::time::Duration::from_millis(2_300)).await;
    let waiting = || {
        crate::session_chat_open_questions::refresh(&state, project_id, session_id, None);
        let session = repository
            .get_session(project_id, session_id)
            .expect("session read")
            .expect("session");
        let mut waiting = crate::session_chat_open_questions::open_question_ids(&session);
        waiting.sort();
        waiting
    };
    let mut both = ids.clone();
    both.sort();
    assert_eq!(waiting(), both);
    crate::session_chat_finished_pages::pass(&state, &|_| None);
    assert_eq!(waiting(), both, "an open pull request keeps the page");
    let merged = |_: &str| Some(chrono::Utc::now().timestamp_millis() + 1_000);
    crate::session_chat_finished_pages::pass(&state, &merged);
    assert_eq!(
        waiting(),
        [ids[1].clone()],
        "a pick not sent keeps the page"
    );
    let mut entry = crate::session_chat_resources::read_entries(&db, project_id, session_id)
        .into_iter()
        .find(|entry| entry.id == ids[0])
        .expect("the page's index entry");
    crate::visual_pages::hydrate_page_resource_entry(&state.paths.root_dir, &mut entry);
    assert_eq!(entry.over_because.as_deref(), Some("Merged"));
    assert_eq!(entry.status, "waiting", "it can still be answered");
    // A pick saved on it after it left puts it back by itself.
    let left = state
        .paths
        .root_dir
        .join("visual-pages")
        .join(format!("{}.json", ids[0]));
    let saved = std::fs::read(&left).expect("record");
    let mut late: Value = serde_json::from_slice(&saved).expect("json");
    late["draft"] = json!({ "picks": { "merge": "no" }, "fields": { "merge": "no" } });
    std::fs::write(&left, late.to_string()).expect("write");
    crate::session_chat_finished_pages::pass(&state, &merged);
    assert_eq!(waiting(), both, "a late pick brings the page back");
    std::fs::write(&left, &saved).expect("write");
    crate::session_chat_open_questions::set_removed(&state, project_id, session_id, &ids[0])
        .expect("remove");
    // Mark as unread in Recent: it waits again, for good.
    crate::session_chat_open_questions::unset_removed(&state, project_id, session_id, &ids[0])
        .expect("restore");
    crate::session_chat_finished_pages::pass(&state, &merged);
    assert_eq!(waiting(), both);
    let kept: Value = serde_json::from_slice(&std::fs::read(&left).expect("record")).expect("json");
    assert!(
        kept.get("overBecause").is_none(),
        "dismissed later, it says Dismissed"
    );
}

/// For later on a page that asks nothing and was opened stays set, also through a later refresh
/// and a new version of the page (W1195: it switched back by itself right after the click). Once
/// the page is seen, the mark is refused with a reason instead of being dropped.
#[tokio::test]
async fn for_later_on_an_opened_page_stays_and_follows_its_new_version() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let session = chat_session(&repository, temp.path());
    let project_id = session["projectId"].as_str().expect("projectId");
    let session_id = session["sessionId"].as_str().expect("sessionId");
    let html = "<!DOCTYPE html><html><body><h1>Prices</h1><p>Four times as much.</p></body></html>";
    let publish = |replaces: Vec<String>| {
        call(
            &state,
            "/api/publishVisualPage",
            json!({
                "title": "How much more expensive is it?", "html": html, "replaces": replaces,
                "sessionRef": crate::ids::create_global_session_ref(&server_id, project_id, session_id),
            }),
        )
    };
    let newest = || {
        crate::session_chat_open_questions::read_published_page_ids(&db, project_id, session_id)
            .pop()
            .expect("the published page")
    };
    let press = |kind: &'static str, id: String| {
        call(
            &state,
            "/api/answerSessionChatPrompt",
            json!({
                "projectId": project_id, "sessionId": session_id,
                "kind": kind, "questionId": id, "later": true,
            }),
        )
    };
    let later = || crate::session_chat_open_questions::read_later_ids(&db, project_id, session_id);
    assert_eq!(publish(vec![]).await.response.status(), StatusCode::OK);
    let first = newest();
    tokio::time::sleep(std::time::Duration::from_millis(2_300)).await;
    let opened = press("pageOpened", first.clone()).await;
    assert_eq!(opened.response.status(), StatusCode::OK);
    let marked = press("questionForLater", first.clone()).await;
    assert_eq!(marked.response.status(), StatusCode::OK);
    assert_eq!(later(), vec![first.clone()], "right after the click");
    crate::session_chat_open_questions::refresh(&state, project_id, session_id, None);
    assert_eq!(later(), vec![first.clone()], "after the next refresh");

    assert_eq!(
        publish(vec![first.clone()]).await.response.status(),
        StatusCode::OK
    );
    let second = newest();
    assert_ne!(second, first);
    crate::session_chat_open_questions::refresh(&state, project_id, session_id, None);
    assert_eq!(later(), vec![second.clone()], "on the new version at once");
    tokio::time::sleep(std::time::Duration::from_millis(2_300)).await;
    crate::session_chat_open_questions::refresh(&state, project_id, session_id, None);
    assert_eq!(later(), vec![second.clone()], "once it is listed");

    assert_eq!(
        press("questionRemove", second.clone())
            .await
            .response
            .status(),
        StatusCode::OK
    );
    assert!(later().is_empty(), "seen");
    let refused = press("questionForLater", second).await;
    assert_ne!(refused.response.status(), StatusCode::OK);
    assert!(later().is_empty());
}

/// Nobody sees a question that never comes back: a snooze that ended before anything read the chat
/// again (a sleeping one, after a restart) must survive the next question put off there.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_whose_snooze_ended_comes_back_when_another_is_put_off() {
    use crate::session_chat_open_questions as questions;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let session = chat_session(&repository, temp.path());
    let project_id = session["projectId"].as_str().expect("projectId");
    let session_id = session["sessionId"].as_str().expect("sessionId");
    crate::coordinators::insert_coordinator(&db, project_id, session_id, "", "").expect("lead");
    let key = (project_id.to_string(), session_id.to_string());
    crate::coordinators::mark_coordinator_v2(&db, &key).expect("v2");
    for html in [PAGE, OWN_SCRIPT] {
        let params = json!({
            "title": "Ask", "html": html,
            "sessionRef": crate::ids::create_global_session_ref(&server_id, project_id, session_id),
        });
        let published = call(&state, "/api/publishVisualPage", params).await;
        assert_eq!(published.response.status(), StatusCode::OK);
    }
    let pages = questions::read_published_page_ids(&db, project_id, session_id);
    let now = chrono::Utc::now().timestamp_millis();
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson,
            '$.sessionChatQuestionsForLater', json(?2), '$.sessionChatQuestionsForLaterUntil', json(?3))
        WHERE sessionId = ?1",
        rusqlite::params![
            session_id,
            json!([pages[0]]).to_string(),
            json!({ pages[0].as_str(): now - 1_000 }).to_string()
        ],
    )
    .expect("a snooze that ended");

    let end = Some(now + 86_400_000);
    questions::set_later(&state, project_id, session_id, &pages[1], true, end).expect("snooze");

    let put_off = questions::read_later_ids(&db, project_id, session_id);
    assert_eq!(
        put_off,
        [pages[1].as_str()],
        "only the other one is put off"
    );
    let back = questions::read_reminded_ids(&db, project_id, session_id);
    assert_eq!(back, [pages[0].as_str()], "the ended one is a reminder");
}

/// Pruning an expired snooze's end and forgetting its For later id happen in one write
/// transaction: if forgetting the id fails, the end must roll back too instead of leaving the
/// question put off with no end.
#[tokio::test(flavor = "multi_thread")]
async fn an_ended_snooze_rolls_back_both_fields_when_the_write_fails() {
    use crate::session_chat_open_questions as questions;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let session = chat_session(&repository, temp.path());
    let project_id = session["projectId"].as_str().expect("projectId");
    let session_id = session["sessionId"].as_str().expect("sessionId");
    crate::coordinators::insert_coordinator(&db, project_id, session_id, "", "").expect("lead");
    let key = (project_id.to_string(), session_id.to_string());
    crate::coordinators::mark_coordinator_v2(&db, &key).expect("v2");
    let params = json!({
        "title": "Ask", "html": PAGE,
        "sessionRef": crate::ids::create_global_session_ref(&server_id, project_id, session_id),
    });
    let published = call(&state, "/api/publishVisualPage", params).await;
    assert_eq!(published.response.status(), StatusCode::OK);
    let pages = questions::read_published_page_ids(&db, project_id, session_id);
    let [page_id] = pages.as_slice() else {
        panic!("expected one published page: {pages:?}");
    };
    let ended_at = chrono::Utc::now().timestamp_millis() - 1_000;
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson,
            '$.sessionChatQuestionsForLater', json(?2), '$.sessionChatQuestionsForLaterUntil', json(?3))
        WHERE sessionId = ?1",
        rusqlite::params![
            session_id,
            json!([page_id]).to_string(),
            json!({ page_id.as_str(): ended_at }).to_string(),
        ],
    )
    .expect("seed ended snooze");

    // Fail the second SQLite statement in `change_later` (clearing `LATER_KEY`) after `write_until`
    // has already updated `LATER_UNTIL_KEY`.
    db.execute_batch(
        "CREATE TRIGGER fail_clear_later BEFORE UPDATE ON sessions \
         WHEN json_extract(OLD.runtimeSettingsJson, '$.sessionChatQuestionsForLater') IS NOT \
              json_extract(NEW.runtimeSettingsJson, '$.sessionChatQuestionsForLater') \
         BEGIN SELECT RAISE(ABORT, 'simulated For later write failure'); END;",
    )
    .expect("install trigger");

    questions::refresh(&state, project_id, session_id, None);

    // Both writes rolled back together: the expired end is still stored, so the question does not
    // become put off For later with no end.
    let raw_until: Option<i64> = db
        .query_row(
            "SELECT json_extract(runtimeSettingsJson, ?2) FROM sessions WHERE sessionId = ?1",
            rusqlite::params![
                session_id,
                format!("$.sessionChatQuestionsForLaterUntil.\"{page_id}\"")
            ],
            |row| row.get(0),
        )
        .expect("read raw until");
    assert_eq!(
        raw_until,
        Some(ended_at),
        "expired end must roll back when forgetting For later fails"
    );
    assert!(
        questions::read_later_ids(&db, project_id, session_id).is_empty(),
        "question must not stay put off with no end"
    );

    // Once the write can succeed, the next refresh clears both fields atomically.
    db.execute_batch("DROP TRIGGER fail_clear_later")
        .expect("drop trigger");
    questions::refresh(&state, project_id, session_id, None);

    let raw_later: Option<String> = db
        .query_row(
            "SELECT json_extract(runtimeSettingsJson, '$.sessionChatQuestionsForLater') \
             FROM sessions WHERE sessionId = ?1",
            rusqlite::params![session_id],
            |row| row.get(0),
        )
        .expect("read raw later");
    let raw_until_after: Option<i64> = db
        .query_row(
            "SELECT json_extract(runtimeSettingsJson, ?2) FROM sessions WHERE sessionId = ?1",
            rusqlite::params![
                session_id,
                format!("$.sessionChatQuestionsForLaterUntil.\"{page_id}\"")
            ],
            |row| row.get(0),
        )
        .expect("read raw until after");
    assert!(raw_later.is_none(), "For later list cleared: {raw_later:?}");
    assert!(
        raw_until_after.is_none(),
        "expired end cleared: {raw_until_after:?}"
    );
    assert_eq!(
        questions::read_reminded_ids(&db, project_id, session_id),
        [page_id.as_str()],
        "question comes back as a reminder"
    );
}
