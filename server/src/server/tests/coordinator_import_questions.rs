//! `ghostex coordinator import` keeps every open question whole. A question that goes missing on
//! the way is in neither coordinator's Inbox, so nobody would notice.

use super::*;
use crate::coordinators::{
    insert_coordinator, run_coordinator_import, stamp_coordinator, CoordinatorVersion,
    ImportOptions,
};
use crate::session_chat_open_questions::{
    put_off_here, put_offs, read_published_page_ids, remove_without_refresh, set_later, PutOff,
};
use crate::session_needs_you::NeedsYouRecord;
use ghostex_gx_chat_core::transcript::question_forms::form_id;

const FORM: &str = r#"{"title":"Quiz sharing","questions":[
{"tag":"Q41","title":"Settled in words?","choices":["Yes","No"]},
{"tag":"Q42","title":"Where should `/tmp/none.png` go?","detail":"It's <b>one</b> file.","multiple":true,
 "choices":[{"label":"Quiz page","value":"/tmp/none.png","detail":"On top.","recommended":true},"Email"]},
{"tag":"Q43","title":"What should it say?","type":"text","placeholder":"Two words",
 "detail":"As in ![Shot](shots/a%20b.png)."}]}"#;

fn line(role: &str, id: &str, text: &str) -> String {
    json!({
        "type": role, "uuid": id, "timestamp": "2026-12-20T10:00:00.000Z",
        "message": { "role": role, "content": [{ "type": "text", "text": text }] },
    })
    .to_string()
}

fn project_at(repository: &DomainRepository, folder: &std::path::Path) -> String {
    let params = json!({ "name": "App", "path": folder });
    let project = repository
        .create_project(params.as_object().expect("params"))
        .expect("project");
    project["projectId"].as_str().expect("id").to_string()
}

fn coordinator(
    db: &rusqlite::Connection,
    repository: &DomainRepository,
    project: &str,
    title: &str,
    settings: Value,
) -> (String, String) {
    let params = json!({
        "agentId": "claude", "kind": "agent", "projectId": project, "title": title,
        "runtimeSettings": settings,
    });
    let session = repository
        .create_session(params.as_object().expect("params"), true)
        .expect("session");
    let key = (
        project.to_string(),
        session["sessionId"].as_str().expect("id").to_string(),
    );
    insert_coordinator(db, &key.0, &key.1, "", "").expect("coordinator");
    stamp_coordinator(db, &key, CoordinatorVersion::V2).expect("v2");
    key
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_form_moves_whole_and_stays_put_off() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("folder")).expect("create folder");
    let state = test_app_state(paths.clone());
    let transcript = temp.path().join("old.jsonl");
    let said = [
        line(
            "assistant",
            "a1",
            &format!("Decide.\n\n```questions\n{FORM}\n```"),
        ),
        line("user", "u1", "Q41: yes"),
    ];
    std::fs::write(&transcript, said.join("\n") + "\n").expect("transcript");

    std::fs::create_dir_all(temp.path().join("shots")).expect("folder");
    std::fs::write(temp.path().join("shots/a b.png"), b"\x89PNG\r\n\x1a\n").expect("picture");

    let db = crate::storage::open_gxserver_database(&paths).expect("db");
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = project_at(&repository, temp.path());
    let coordinator =
        |title: &str, settings: Value| coordinator(&db, &repository, &project, title, settings);
    let old = coordinator(
        "Old",
        json!({ "agentName": "claude", "agentSessionPath": transcript }),
    );
    let new = coordinator("New", json!({}));
    // For later, which has no end.
    let mark = PutOff {
        id: form_id(FORM),
        until: None,
    };
    put_off_here(&state, &db, &old.0, &old.1, &[mark]).expect("put off");

    let options = ImportOptions {
        no_page: true,
        no_note: true,
        ..ImportOptions::default()
    };
    run_coordinator_import(&state, &db, &repository, &old, &new, &options).expect("import");

    let pages = read_published_page_ids(&db, &new.0, &new.1);
    let [page_id] = pages.as_slice() else {
        panic!("one form is one page: {pages:?}");
    };
    let page = crate::visual_pages::page_overview(&state.paths.root_dir, page_id).expect("page");
    let asked: Vec<&str> = page.questions.iter().map(|q| q.tag.as_str()).collect();
    assert_eq!(asked, ["Q42", "Q43"], "the answered one stays out");
    let html = crate::visual_pages::stored_page(&state.paths.root_dir, page_id)
        .expect("stored")
        .html;
    for kept in [
        "title=\"Where should `/tmp/none.png` go?\" multiple",
        "It's &lt;b&gt;one&lt;/b&gt; file.",
        "<gx-choice value=\"/tmp/none.png\" recommended>Quiz page<small",
        "type=\"text\" placeholder=\"Two words\"",
        "As in <img alt=\"Shot\" src=\"data:image/png;base64,",
    ] {
        assert!(html.contains(kept), "missing: {kept}");
    }
    let put_off = put_offs(&db, &new.0, &new.1);
    assert_eq!(
        put_off,
        [PutOff {
            id: page_id.clone(),
            until: None
        }],
        "it stays put off"
    );
    let todos = |key: &(String, String)| {
        let session = repository.get_session(&key.0, &key.1).expect("read");
        NeedsYouRecord::of(&session.expect("session")).open.len()
    };
    assert_eq!(todos(&new), 0, "and is no bare to-do beside it");

    run_coordinator_import(&state, &db, &repository, &old, &new, &options).expect("again");
    assert_eq!(read_published_page_ids(&db, &new.0, &new.1), pages, "once");
}

/// A Snooze clicked while an import runs waits for it: neither may hold up the other, and the click
/// must not write what the import moved away.
#[tokio::test(flavor = "multi_thread")]
async fn a_snooze_clicked_during_an_import_keeps_the_moved_ones() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("folder")).expect("create folder");
    let state = test_app_state(paths.clone());
    let db = crate::storage::open_gxserver_database(&paths).expect("db");
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = project_at(&repository, temp.path());
    let old = coordinator(&db, &repository, &project, "Old", json!({}));
    let new = coordinator(&db, &repository, &project, "New", json!({}));
    let end = chrono::Utc::now().timestamp_millis() + 3_600_000;
    let moved = PutOff {
        id: "moved".to_string(),
        until: Some(end),
    };

    let moved = [moved];
    put_off_here(&state, &db, &old.0, &old.1, &moved).expect("put off");

    db.execute_batch("BEGIN IMMEDIATE").expect("begin");
    put_off_here(&state, &db, &new.0, &new.1, &moved).expect("moves");
    let click = {
        let (state, new) = (state.clone(), new.clone());
        std::thread::spawn(move || {
            set_later(&state, &new.0, &new.1, "clicked", true, Some(end)).expect("snooze")
        })
    };
    // Long enough for the click to reach the database; it can't get further before the commit.
    std::thread::sleep(std::time::Duration::from_millis(300));
    remove_without_refresh(&state, &db, &old.0, &old.1, "moved").expect("leaves the old one");
    db.execute_batch("COMMIT").expect("commit");
    click.join().expect("click");

    let mut kept: Vec<_> = put_offs(&db, &new.0, &new.1)
        .into_iter()
        .map(|put_off| (put_off.id, put_off.until))
        .collect();
    kept.sort();
    let both = ["clicked", "moved"].map(|id| (id.to_string(), Some(end)));
    assert_eq!(kept, both);
}
