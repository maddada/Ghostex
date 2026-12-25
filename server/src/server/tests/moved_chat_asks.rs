//! A chat that goes to another computer with an open Live page and a to-do: both wait there, and
//! nothing sent from the old copy is taken here or starts the old chat again. Nobody would see such
//! an answer get lost.

use super::*;
use crate::joined_chat::{moved_away, open_asks};
use crate::session_needs_you::{NeedsYouItem, NeedsYouRecord, RUNTIME_KEY};

const PAGES: &str = "visual-pages";
const PAGE: &str = "0123456789abcdef0123456789abcdef";

fn computer(id: &str) -> (tempfile::TempDir, Arc<AppState>, (String, String)) {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state_for(get_gxserver_paths(Some(temp.path().to_path_buf())), id);
    let db = open_gxserver_database(&state.paths).expect("db");
    let repository = DomainRepository::new(&db, id);
    let text = |row: &Value, key: &str| row[key].as_str().expect("id").to_string();
    let project = repository
        .create_project(
            json!({ "name": "App", "path": temp.path() })
                .as_object()
                .expect("params"),
        )
        .expect("project");
    let project_id = text(&project, "projectId");
    let session = repository
        .create_session(
            json!({ "projectId": project_id, "kind": "agent", "agentId": "claude",
                "title": "Pick a database", "runtimeSettings": { "agentName": "claude" } })
            .as_object()
            .expect("params"),
            false,
        )
        .expect("session");
    let key = (project_id, text(&session, "sessionId"));
    (temp, state, key)
}

fn add_to_runtime(state: &AppState, key: &(String, String), added: Map<String, Value>) {
    let mut runtime = crate::agents::object_field(&session(state, key), "runtimeSettings");
    runtime.extend(added);
    let db = open_gxserver_database(&state.paths).expect("db");
    let mut update = Map::new();
    update.insert("projectId".into(), json!(key.0));
    update.insert("sessionId".into(), json!(key.1));
    update.insert("runtimeSettings".into(), Value::Object(runtime));
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .update_session(&update)
        .expect("update");
}

fn session(state: &AppState, key: &(String, String)) -> Value {
    let db = open_gxserver_database(&state.paths).expect("db");
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&key.0, &key.1)
        .expect("read")
        .expect("session")
}

fn record(state: &AppState) -> Value {
    let path = state.paths.root_dir.join(format!("{PAGES}/{PAGE}.json"));
    serde_json::from_slice(&std::fs::read(path).expect("record")).expect("json")
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_for_the_user_goes_along_and_the_old_copy_takes_no_answer() {
    let (_here, laptop, old) = computer("S7k");
    let (_there, studio, new) = computer("S8k");
    let reference = |state: &AppState, key: &(String, String)| {
        format!("{}:{}:{}", state.metadata.server_id, key.0, key.1)
    };

    let pages = laptop.paths.root_dir.join(PAGES);
    std::fs::create_dir_all(&pages).expect("pages");
    std::fs::write(pages.join(format!("{PAGE}.html")), "<p>Which database?</p>").expect("html");
    let stored = json!({ "sessionRef": reference(&laptop, &old), "title": "Which database?" });
    std::fs::write(pages.join(format!("{PAGE}.json")), stored.to_string()).expect("record");
    let db = open_gxserver_database(&laptop.paths).expect("db");
    let to_do = NeedsYouRecord {
        last: 4,
        open: vec![NeedsYouItem {
            tag: "Q4".into(),
            title: "Sign in to the bank".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut runtime = Map::new();
    runtime.insert(RUNTIME_KEY.into(), json!(to_do));
    add_to_runtime(&laptop, &old, runtime);
    crate::session_chat_open_questions::note_published_page(&laptop, &db, &old, PAGE);

    // It travels as JSON, through the app.
    let packed =
        open_asks::OpenAsks::of(&laptop, &db, &old, &session(&laptop, &old)).expect("asks");
    assert!(packed.any_open());
    assert_eq!(packed.pages.len(), 1);
    let arrived: open_asks::OpenAsks =
        serde_json::from_value(json!(packed)).expect("the other computer reads it");
    let mut runtime = Map::new();
    arrived.write_to(&mut runtime);
    add_to_runtime(&studio, &new, runtime);
    let studio_db = open_gxserver_database(&studio.paths).expect("db");
    let repository = DomainRepository::new(&studio_db, studio.metadata.server_id.as_str());
    arrived
        .place(&studio, &studio_db, &repository, &new)
        .expect("placed");

    assert_eq!(
        record(&studio)["sessionRef"],
        json!(reference(&studio, &new))
    );
    assert!(record(&studio)["answeredAt"].is_null());
    assert_eq!(
        NeedsYouRecord::of(&session(&studio, &new)).open[0].title,
        "Sign in to the bank"
    );

    let to = moved_away::Elsewhere {
        server_id: studio.metadata.server_id.to_string(),
        project_id: new.0.clone(),
        session_id: new.1.clone(),
        computer: "studio".into(),
    };
    let mut runtime = Map::new();
    runtime.insert(
        "movedTo".into(),
        json!({ "serverId": to.server_id, "projectId": to.project_id,
            "sessionId": to.session_id, "computer": to.computer }),
    );
    add_to_runtime(&laptop, &old, runtime);
    open_asks::let_go(&laptop, &db, &old, &to);

    // The computers are not connected: the page says so, and keeps nothing.
    let path = format!("/visual/{PAGE}/answers");
    let sent = Body::from(json!({ "answers": { "db": "Postgres" } }).to_string());
    let Ok(answer) = crate::visual_pages::moved::pass_on(&laptop, &path, sent).await else {
        panic!("the old copy took the answer itself");
    };
    assert_eq!(answer.response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(record(&laptop)["answers"].is_null() && record(&laptop)["answeredAt"].is_null());

    // A message to the closed row is refused with the reason, and nothing starts its agent.
    let params = json!({ "projectId": old.0, "sessionId": old.1, "text": "hello" });
    let refused = moved_away::pass_on(
        &laptop,
        "/api/sendSessionChatMessage",
        params.as_object().expect("params"),
    )
    .await
    .expect("the chat is elsewhere")
    .expect_err("studio is not connected");
    assert!(
        refused.message.contains("Nothing was sent"),
        "{}",
        refused.message
    );
    assert!(moved_away::wake_refusal(&session(&laptop, &old)).is_some());
    assert!(moved_away::wake_refusal(&session(&studio, &new)).is_none());
}
