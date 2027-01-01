//! What an app hears about: its own chats and nothing beside them, in order and without gaps it
//! isn't told of.

use super::*;
use crate::domain::DomainRepository;
use crate::outside_apps::store::{Closing, Projects};
use crate::server::tests::helpers::test_app_state;

pub(in crate::outside_apps) struct Rig {
    pub(in crate::outside_apps) state: Arc<AppState>,
    _folder: tempfile::TempDir,
    pub(in crate::outside_apps) shop: (String, String),
    pub(in crate::outside_apps) diary: (String, String),
}

/// A gxserver with the projects Shop and Diary, a chat in each, and the app Claude in Shop only.
pub(in crate::outside_apps) fn rig() -> Rig {
    let folder = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(folder.path().join("ghostex")));
    let state = test_app_state(paths);
    let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let [shop, diary] = ["Shop", "Diary"].map(|name| {
        let path = folder.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        let project = json!({ "name": name, "path": path });
        let project = repository.create_project(project.as_object().unwrap());
        let project = project.unwrap()["projectId"].as_str().unwrap().to_string();
        let chat = json!({ "projectId": project, "kind": "agent", "title": format!("{name} chat"), "agentId": "claude", "lifecycleState": "running" });
        let chat = repository.create_session(chat.as_object().unwrap(), false);
        let chat = chat.unwrap()["sessionId"].as_str().unwrap().to_string();
        (project, chat)
    });
    let runtime = &state.outside_apps.runtime;
    runtime.work_in(&state);
    let app = json!({
        "id": "app-1", "name": "Claude", "returnHost": "claude.ai", "clientId": "client",
        "level": Level::Look, "enabled": true, "connectedAtMs": 1,
        "tokens": { "access": [{ "hash": "x", "expiresAtMs": now_ms() + 3_600_000 }] },
        "projects": Projects::Only([shop.0.clone()].into_iter().collect()),
    });
    let app = serde_json::from_value(app).unwrap();
    let added = runtime.store.change(|apps| {
        apps.on = true;
        apps.add(app, now_ms()).is_some()
    });
    assert_eq!(added, Ok(true));
    Rig {
        state,
        _folder: folder,
        shop,
        diary,
    }
}

impl Rig {
    pub(in crate::outside_apps) fn runtime(&self) -> &Arc<Runtime> {
        &self.state.outside_apps.runtime
    }

    pub(in crate::outside_apps) fn app(&self) -> OutsideApp {
        (self.runtime().store).read(|apps| apps.app("app-1").cloned().unwrap())
    }

    pub(in crate::outside_apps) fn happens(&self, what: What, at: &(String, String)) {
        self.runtime().events.note(what, &at.0, &at.1, None);
    }

    /// Holds the next reading until the user has done this and something happened in Shop.
    pub(in crate::outside_apps) fn while_reading(&self, closing: Closing) {
        let (runtime, shop) = (self.runtime().clone(), self.shop.clone());
        self.runtime().while_reading(move || {
            let _ = runtime.store.close(closing);
            runtime.events.note(What::Finished, &shop.0, &shop.1, None);
        });
    }

    async fn poll(&self, params: Value) -> Result<Value, (i64, Option<Value>)> {
        let got = poll(self.runtime(), &self.app(), &params).await;
        got.map_err(|wrong| (wrong.code, wrong.data))
    }
}

pub(in crate::outside_apps) async fn until(what: impl Fn() -> bool) {
    for _ in 0..500 {
        if what() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it didn't happen");
}

fn finished(cursor: &Value) -> Value {
    json!({ "name": "chat.finished", "cursor": cursor })
}

#[tokio::test]
async fn an_app_hears_of_its_own_chats_only() {
    let rig = rig();
    rig.happens(What::Finished, &rig.shop);
    let begun = rig.poll(finished(&Value::Null)).await.unwrap();
    assert_eq!(begun["events"], json!([]), "nothing from before it asked");

    rig.happens(What::Finished, &rig.diary);
    let got = rig.poll(finished(&begun["cursor"])).await.unwrap();
    assert_eq!(
        (&got["events"], &got["hasMore"]),
        (&json!([]), &json!(false))
    );

    rig.happens(What::Finished, &rig.shop);
    rig.happens(What::NeedsUser, &rig.shop);
    rig.happens(What::Finished, &rig.shop);
    let mut one = finished(&begun["cursor"]);
    one["maxEvents"] = json!(1);
    let got = rig.poll(one).await.unwrap();
    assert_eq!(got["hasMore"], json!(true));
    let data = &got["events"][0]["data"];
    assert_eq!(data["chat"], format!("{}:{}", rig.shop.0, rig.shop.1));
    assert_eq!(
        (&data["title"], &data["projectName"]),
        (&json!("Shop chat"), &json!("Shop"))
    );
    let rest = rig.poll(finished(&got["cursor"])).await.unwrap();
    assert_eq!(rest["events"].as_array().unwrap().len(), 1);
    assert_ne!(rest["events"][0]["eventId"], got["events"][0]["eventId"]);
    assert_eq!(
        (&rest["hasMore"], &rest["truncated"]),
        (&json!(false), &json!(false))
    );
    let none = rig.poll(finished(&rest["cursor"])).await.unwrap();
    assert_eq!(none["events"], json!([]));
}

#[tokio::test]
async fn a_gap_is_told_only_when_its_own_events_are_gone() {
    let rig = rig();
    let begun = rig.poll(finished(&Value::Null)).await.unwrap()["cursor"].clone();
    for _ in 0..KEPT_MAX + 5 {
        rig.happens(What::Finished, &rig.diary);
    }
    let got = rig.poll(finished(&begun)).await.unwrap();
    assert_eq!(
        got["truncated"],
        json!(false),
        "how much the Diary does is not its business"
    );
    rig.happens(What::Finished, &rig.shop);
    for _ in 0..KEPT_MAX {
        rig.happens(What::Working, &rig.diary);
    }
    let got = rig.poll(finished(&begun)).await.unwrap();
    assert_eq!(
        (&got["truncated"], &got["events"]),
        (&json!(true), &json!([]))
    );
    let old = rig.poll(finished(&json!("1000"))).await.unwrap();
    assert_eq!(old["truncated"], json!(true), "from before this server ran");
}

#[tokio::test]
async fn only_what_it_reaches_can_be_named() {
    let rig = rig();
    let named =
        |key: &str, id: String| json!({ "name": "chat.finished", "arguments": { key: [id] } });
    assert!(rig
        .poll(named("projects", rig.shop.0.clone()))
        .await
        .is_ok());
    let diary = format!("{}:{}", rig.diary.0, rig.diary.1);
    for asked in [
        named("projects", rig.diary.0.clone()),
        named("chats", diary),
        named("folders", "x".into()),
        json!({ "name": "chat.finished", "arguments": { "projects": "all" } }),
        json!({ "name": "chat.finished", "cursor": 7 }),
        json!({ "name": "chat.finished", "cursor": "-7" }),
    ] {
        assert_eq!(
            rig.poll(asked.clone()).await.unwrap_err().0,
            -32602,
            "{asked}"
        );
    }
    let unknown = rig.poll(json!({ "name": "chat.deleted" })).await;
    assert_eq!(
        unknown.unwrap_err(),
        (-32023, Some(json!({ "kind": "event" })))
    );
}

#[tokio::test]
async fn an_app_shut_out_hears_nothing_more() {
    let rig = rig();
    let begun = rig.poll(finished(&Value::Null)).await.unwrap()["cursor"].clone();
    let app = rig.app();
    rig.happens(What::Finished, &rig.shop);
    let _ = rig.runtime().store.close(Closing::SignOut("app-1".into()));
    let got = poll(rig.runtime(), &app, &finished(&begun)).await;
    assert_eq!(got.unwrap_err().code, -32024);
}

fn app_off() -> Closing {
    Closing::AppOff("app-1".into())
}

fn no_projects() -> Closing {
    Closing::OnlyProjects("app-1".into(), Vec::new())
}

#[tokio::test]
async fn a_poll_tells_nothing_the_user_took_away_while_it_read() {
    let rig = rig();
    let begun = rig.poll(finished(&Value::Null)).await.unwrap()["cursor"].clone();
    rig.while_reading(no_projects());
    let got = rig.poll(finished(&begun)).await.unwrap();
    assert!(rig.runtime().has_read());
    assert_eq!(
        (&got["events"], &got["hasMore"], &got["truncated"]),
        (&json!([]), &json!(false), &json!(false))
    );
    rig.while_reading(app_off());
    let got = rig.poll(finished(&begun)).await;
    assert_eq!(
        got.unwrap_err(),
        (-32024, Some(json!({ "reason": NOT_ANY_MORE })))
    );
}

async fn opened(rig: &Rig, params: &Value) -> axum::body::BodyDataStream {
    let opened = stream(rig.runtime(), &rig.app(), &json!(9), params).await;
    let mut read = (opened.map_err(|wrong| wrong.code).unwrap())
        .into_body()
        .into_data_stream();
    let active = next(&mut read).await.unwrap();
    assert_eq!(active["method"], "notifications/events/active");
    read
}

/// The app in both projects, and where it stands.
async fn in_both(rig: &Rig) -> Value {
    let both = vec![rig.shop.0.clone(), rig.diary.0.clone()];
    let more = rig.runtime().store.change(|apps| {
        apps.app_mut("app-1").unwrap().projects = Projects::Only(both);
    });
    assert_eq!(more, Ok(()));
    rig.poll(finished(&Value::Null)).await.unwrap()["cursor"].clone()
}

fn without_shop(rig: &Rig) -> Closing {
    Closing::OnlyProjects("app-1".into(), vec![rig.diary.0.clone()])
}

#[tokio::test]
async fn a_stream_tells_nothing_the_user_took_away_while_it_read() {
    let rig = rig();
    let begun = in_both(&rig).await;
    let mut read = opened(&rig, &finished(&begun)).await;
    rig.while_reading(without_shop(&rig));
    rig.runtime().events.wake();
    until(|| rig.runtime().has_read()).await;
    rig.happens(What::Finished, &rig.diary);
    let event = next(&mut read).await.unwrap();
    assert_eq!(event["params"]["data"]["title"], "Diary chat");

    rig.while_reading(app_off());
    rig.runtime().events.wake();
    let ended = next(&mut read).await.unwrap();
    assert_eq!(ended["method"], "notifications/events/terminated");
}

#[tokio::test]
async fn an_event_that_waits_in_a_stream_goes_with_its_project() {
    let rig = rig();
    let begun = in_both(&rig).await;
    rig.happens(What::Finished, &rig.shop);
    rig.happens(What::Finished, &rig.diary);
    let mut read = opened(&rig, &finished(&begun)).await;
    // Both events wait for an app that doesn't read on.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _ = rig.runtime().store.close(without_shop(&rig));
    let event = next(&mut read).await.unwrap();
    assert_eq!(event["params"]["data"]["title"], "Diary chat");
}

/// The next message of a stream.
async fn next(read: &mut axum::body::BodyDataStream) -> Option<Value> {
    use futures_util::StreamExt as _;
    let frame = tokio::time::timeout(Duration::from_secs(20), read.next()).await;
    let frame = frame.expect("a message in time")?.unwrap();
    let text = std::str::from_utf8(&frame).unwrap();
    Some(serde_json::from_str(text.strip_prefix("data: ").unwrap()).unwrap())
}

#[tokio::test]
async fn a_stream_brings_events_and_ends_with_the_app() {
    let rig = rig();
    let params = json!({ "name": "chat.needs_user", "heartbeatMs": 1 });
    let (app, id) = (rig.app(), json!(9));
    let open = || stream(rig.runtime(), &app, &id, &params);
    let mut read = open()
        .await
        .map_err(|wrong| wrong.code)
        .unwrap()
        .into_body()
        .into_data_stream();
    let active = next(&mut read).await.unwrap();
    assert_eq!(active["method"], "notifications/events/active");
    assert_eq!(
        active["params"]["heartbeatMs"], 5_000,
        "not as often as it likes"
    );
    assert_eq!(active["params"]["_meta"][STREAM_KEY], 9);

    rig.happens(What::NeedsUser, &rig.diary);
    rig.happens(What::NeedsUser, &rig.shop);
    let event = next(&mut read).await.unwrap();
    assert_eq!(event["method"], "notifications/events/event");
    assert_eq!(event["params"]["data"]["title"], "Shop chat");
    assert!(event["params"]["cursor"].is_string());

    // A few at a time, and a closed one makes room.
    let mut more = Vec::new();
    for _ in 1..AT_ONCE {
        more.push(open().await.map_err(|wrong| wrong.code).unwrap());
    }
    assert_eq!(open().await.map(|_| ()).unwrap_err().code, -32025);
    more.clear();
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(open().await.map_err(|wrong| wrong.code).unwrap());

    let _ = rig.runtime().store.close(Closing::SignOut("app-1".into()));
    rig.happens(What::NeedsUser, &rig.shop);
    let ended = next(&mut read).await.unwrap();
    assert_eq!(ended["method"], "notifications/events/terminated");
    let last = next(&mut read).await.unwrap();
    assert_eq!(
        (&last["id"], &last["result"]["resultType"]),
        (&json!(9), &json!("complete"))
    );
    assert_eq!(next(&mut read).await, None);
}

#[tokio::test]
async fn waiting_with_only_the_chat_says_how_it_stands() {
    let rig = rig();
    let chat = format!("{}:{}", rig.shop.0, rig.shop.1);
    let said = wait_for_chat(&rig.state, &rig.app(), &json!({ "chat": chat })).await;
    let said = said.unwrap();
    assert_eq!((&said["over"], &said["chat"]), (&json!(true), &json!(chat)));
    let diary = format!("{}:{}", rig.diary.0, rig.diary.1);
    let said = wait_for_chat(&rig.state, &rig.app(), &json!({ "chat": diary })).await;
    assert_eq!(said, Err(super::super::reach::NO_CHAT.to_string()));
    let unknown = json!({ "message": "x" });
    let said = wait_for_chat(&rig.state, &rig.app(), &unknown).await;
    assert_eq!(said, Err(super::super::send::NO_MESSAGE.to_string()));
    let said = wait_for_chat(&rig.state, &rig.app(), &json!({})).await;
    assert!(said.is_err());
}

#[test]
fn a_message_is_done_when_the_turn_it_began_is() {
    let log = Log::default();
    let note = |what| log.note(what, "P1", "G1", None);
    let over = |about: &Heard, working| is_over(&log, "P1:G1", working, true, Some(about));
    let mut about = Heard {
        chat: "P1:G1".into(),
        said: Value::Null,
        sent_ms: None,
        waits: true,
    };
    // The turn before it says nothing about it.
    note(What::Finished);
    assert!(!over(&about, false), "it waits");
    about.waits = false;
    assert!(over(&about, false), "it won't be sent");
    let last = locked(&log.kept).last_ms;
    about.sent_ms = Some(last);
    assert!(!over(&about, false), "sent, but the agent hasn't begun yet");
    assert!(!over(&about, true));
    log.note(What::Finished, "P1", "G2", None);
    assert!(!over(&about, true), "another chat's end");
    note(What::NeedsUser);
    assert!(over(&about, false));
    note(What::Working);
    assert!(!over(&about, false), "the user answered");
    note(What::Finished);
    assert!(over(&about, false));
    about.sent_ms = Some(last - BEGINS_WITHIN_MS - 60_000);
    assert!(
        is_over(&Log::default(), "P1:G1", false, false, Some(&about)),
        "nothing ever began"
    );
}

#[tokio::test]
async fn what_a_chat_does_becomes_an_event() {
    let rig = rig();
    let session = |source: &str| {
        json!({
            "projectId": rig.shop.0, "sessionId": rig.shop.1,
            "runtimeSettings": { "agentActivity": { "activity": "attention", "attentionSource": source } },
        })
    };
    let turn_over = crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE;
    let see = |previous, next, source: &str, entered, bell| {
        observe_activity(&rig.state, previous, next, &session(source), entered, bell);
        let kept = locked(&rig.runtime().events.kept);
        kept.all.back().map(|event| (event.what, kept.all.len()))
    };
    assert_eq!(
        see("working", "attention", turn_over, true, false),
        Some((What::Finished, 1))
    );
    assert_eq!(
        see("attention", "working", "", false, false),
        Some((What::Working, 2))
    );
    assert_eq!(
        see("working", "attention", "", true, true).unwrap().1,
        2,
        "a bell is no news"
    );
    assert_eq!(
        see("working", "attention", "", true, false),
        Some((What::NeedsUser, 3))
    );
    assert_eq!(see("attention", "idle", "", false, false).unwrap().1, 3);
    assert_eq!(
        see("working", "idle", "", false, false),
        Some((What::Finished, 4))
    );
}
