//! `ghostex coordinator import` keeps every open question whole. A question that goes missing on
//! the way is in neither coordinator's Inbox, so nobody would notice.

use super::*;
use crate::coordinators::{
    insert_coordinator, run_coordinator_import, stamp_coordinator, CoordinatorVersion,
    ImportOptions,
};
use crate::session_chat_open_questions::{put_off_here, put_offs, read_published_page_ids, PutOff};
use crate::session_needs_you::NeedsYouRecord;
use ghostex_gx_chat_core::transcript::question_forms::form_id;

const FORM: &str = r#"{"title":"Quiz sharing","questions":[
{"tag":"Q41","title":"Settled in words?","choices":["Yes","No"]},
{"tag":"Q42","title":"Where should `/tmp/none.png` go?","detail":"It's <b>one</b> file.","multiple":true,
 "choices":[{"label":"Quiz page","value":"/tmp/none.png","detail":"On top.","recommended":true},"Email"]},
{"tag":"Q43","title":"What should it say?","type":"text","placeholder":"Two words"}]}"#;

fn line(role: &str, id: &str, text: &str) -> String {
    json!({
        "type": role, "uuid": id, "timestamp": "2026-12-20T10:00:00.000Z",
        "message": { "role": role, "content": [{ "type": "text", "text": text }] },
    })
    .to_string()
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

    let db = crate::storage::open_gxserver_database(&paths).expect("db");
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = repository
        .create_project(
            json!({ "name": "App", "path": temp.path() })
                .as_object()
                .expect("params"),
        )
        .expect("project")["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();
    let coordinator = |title: &str, settings: Value| {
        let params = json!({
            "agentId": "claude", "kind": "agent", "projectId": project, "title": title,
            "runtimeSettings": settings,
        });
        let session = repository
            .create_session(params.as_object().expect("params"), true)
            .expect("session");
        let key = (
            project.clone(),
            session["sessionId"].as_str().expect("id").to_string(),
        );
        insert_coordinator(&db, &key.0, &key.1, "", "").expect("coordinator");
        stamp_coordinator(&db, &key, CoordinatorVersion::V2).expect("v2");
        key
    };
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
