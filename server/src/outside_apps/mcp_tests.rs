//! MCP over the made-up app's calls: both generations of the protocol, what each level offers, and
//! that an app sees its own projects and nothing beside them.

use std::sync::Arc;

use axum::http::{HeaderMap, HeaderName, HeaderValue};

use super::super::reach::Reach;
use super::super::service::now_ms;
use super::super::store::{Closing, Level, Projects, Store};
use super::*;
use crate::domain::DomainRepository;
use crate::server::tests::helpers::test_app_state;
use crate::server::AppState;

struct Rig {
    state: Option<Arc<AppState>>,
    runtime: Arc<Runtime>,
    folder: tempfile::TempDir,
}

fn rig(level: Level, projects: Projects) -> Rig {
    let folder = tempfile::tempdir().unwrap();
    let runtime = Arc::new(Runtime::new(Store::load(folder.path()), Box::new(|_| {})));
    let app = json!({
        "id": "app-1", "name": "Claude", "returnHost": "claude.ai", "clientId": "client",
        "level": level, "enabled": true, "connectedAtMs": 1, "projects": projects,
    });
    let app = serde_json::from_value(app).unwrap();
    let added = runtime.store.change(|apps| {
        apps.on = true;
        apps.add(app, now_ms()).is_some()
    });
    assert_eq!(added, Ok(true));
    Rig {
        state: None,
        runtime,
        folder,
    }
}

impl Rig {
    fn app(&self) -> OutsideApp {
        (self.runtime.store).read(|apps| apps.app("app-1").cloned().unwrap())
    }

    async fn post(&self, headers: &[(&str, &str)], body: Value) -> (u16, Value) {
        let mut all = HeaderMap::new();
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes()).unwrap();
            all.insert(name, HeaderValue::from_str(value).unwrap());
        }
        let asked = Asked::post(all, body.to_string().into_bytes());
        let got = answer(&self.runtime, &self.app(), &asked).await;
        let status = got.status().as_u16();
        let body = axum::body::to_bytes(got.into_body(), usize::MAX);
        let body = body.await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    /// A request as a client of the new version sends it.
    async fn modern(&self, method: &str, mut params: Value) -> (u16, Value) {
        params["_meta"] = json!({ VERSION_KEY: MODERN, CAPABILITIES_KEY: {} });
        let mut headers = vec![("mcp-protocol-version", MODERN), ("mcp-method", method)];
        let name = params["name"].as_str().unwrap_or_default().to_string();
        if !name.is_empty() {
            headers.push(("mcp-name", &name));
        }
        let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        self.post(&headers, body).await
    }

    /// A tool's answer, or its error's words.
    async fn call(&self, name: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({ "name": name, "arguments": arguments });
        let (status, body) = self.modern("tools/call", params).await;
        assert_eq!(status, 200, "{body}");
        let text = body["result"]["content"][0]["text"].as_str().unwrap();
        if body["result"]["isError"] == json!(true) {
            return Err(text.to_string());
        }
        Ok(serde_json::from_str(text).unwrap())
    }

    /// Lets the tools work in a gxserver with two projects, each with a chat, and answers
    /// `(project, chat)` of both.
    fn with_chats(&mut self) -> [(String, String); 2] {
        let paths = crate::paths::get_gxserver_paths(Some(self.folder.path().join("ghostex")));
        let state = test_app_state(paths);
        let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let made = ["Shop", "Diary"].map(|name| {
            let path = self.folder.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            let project = json!({ "name": name, "path": path });
            let project = repository.create_project(project.as_object().unwrap());
            let project = project.unwrap()["projectId"].as_str().unwrap().to_string();
            let chat = json!({ "projectId": project, "kind": "agent", "title": format!("{name} chat"), "agentId": "claude", "lifecycleState": "running" });
            let chat = repository.create_session(chat.as_object().unwrap(), false);
            let chat = chat.unwrap()["sessionId"].as_str().unwrap().to_string();
            (project, chat)
        });
        // As in Ghostex: the tools and the server they work in share one list of apps.
        let app = self.app();
        self.runtime = state.outside_apps.runtime.clone();
        let added = self.runtime.store.change(|apps| {
            apps.on = true;
            apps.add(app, now_ms()).is_some()
        });
        assert_eq!(added, Ok(true));
        self.runtime.work_in(&state);
        self.state = Some(state);
        made
    }
}

#[tokio::test]
async fn both_generations_get_their_answers() {
    let rig = rig(Level::Look, Projects::All);
    let (status, body) = rig.modern("server/discover", json!({})).await;
    let result = &body["result"];
    assert_eq!((status, &body["id"]), (200, &json!(7)));
    assert_eq!(result["supportedVersions"], json!([MODERN]));
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["cacheScope"], "private");
    assert_eq!(result["_meta"][SERVER_KEY]["name"], "ghostex");
    assert_eq!(rig.modern("resources/list", json!({})).await.0, 404);

    let open = |version: &str| json!({ "jsonrpc": "2.0", "id": "a", "method": "initialize", "params": { "protocolVersion": version, "capabilities": {} } });
    for (asked, given) in [("2025-06-18", "2025-06-18"), ("2020-01-01", OPENING[0])] {
        let (status, body) = rig.post(&[], open(asked)).await;
        assert_eq!((status, &body["id"]), (200, &json!("a")));
        assert_eq!(body["result"]["protocolVersion"], given);
    }
    let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(rig.post(&[], ready).await, (202, Value::Null));
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
    let old = [("mcp-protocol-version", "2025-06-18")];
    let (_, body) = rig.post(&old, list).await;
    let tools = body["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "list_projects"));
    assert_eq!(body["result"]["resultType"], Value::Null);
}

#[tokio::test]
async fn what_does_not_fit_together_is_refused() {
    let rig = rig(Level::Look, Projects::All);
    let meta = json!({ VERSION_KEY: MODERN, CAPABILITIES_KEY: {} });
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list_projects", "_meta": meta } });
    let version = ("mcp-protocol-version", MODERN);
    let method = ("mcp-method", "tools/call");
    for (headers, code) in [
        (vec![version, method], -32020),
        (vec![version, method, ("mcp-name", "read_chat")], -32020),
        (
            vec![
                version,
                ("mcp-method", "tools/list"),
                ("mcp-name", "list_projects"),
            ],
            -32020,
        ),
        (vec![method, ("mcp-name", "list_projects")], -32020),
        (vec![("mcp-protocol-version", "1900-01-01")], -32022),
    ] {
        let (status, answer) = rig.post(&headers, body.clone()).await;
        assert_eq!(
            (status, &answer["error"]["code"]),
            (400, &json!(code)),
            "{headers:?}"
        );
    }
    let bare = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let (status, answer) = rig
        .post(&[version, ("mcp-method", "tools/list")], bare)
        .await;
    assert_eq!((status, &answer["error"]["code"]), (400, &json!(-32602)));
    // The name in the header may come encoded.
    let coded = ("mcp-name", "=?base64?bGlzdF9wcm9qZWN0cw==?=");
    let (status, _) = rig.post(&[version, method, coded], body).await;
    assert_eq!(status, 200);
    let unknown = rig.modern("tools/call", json!({ "name": "approve" })).await;
    assert_eq!(
        unknown.1["error"],
        json!({ "code": -32602, "message": "Unknown tool" })
    );
    let batch = rig
        .post(
            &[],
            json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }]),
        )
        .await;
    assert_eq!((batch.0, &batch.1["error"]["code"]), (400, &json!(-32600)));
}

#[tokio::test]
async fn no_tool_says_yes_for_the_user() {
    let names = |level| {
        let tools = tools::definitions(level);
        let names = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string());
        names.collect::<Vec<_>>()
    };
    let (look, start) = (names(Level::Look), names(Level::Start));
    assert!(look.iter().all(|name| start.contains(name)));
    for name in &start {
        for never in [
            "approve",
            "permission",
            "setting",
            "file",
            "terminal",
            "close",
            "delete",
            "merge",
            "secret",
        ] {
            assert!(!name.contains(never), "{name}");
        }
    }
    for tool in tools::definitions(Level::Look) {
        assert_eq!(tool["annotations"]["readOnlyHint"], json!(true), "{tool}");
    }
}

#[tokio::test]
async fn an_app_sees_its_own_projects_only() {
    let mut rig = rig(Level::Look, Projects::Only(Vec::new()));
    let [(shop, shop_chat), (diary, diary_chat)] = rig.with_chats();
    let give = |projects: Projects| {
        let given = rig.runtime.store.change(|apps| {
            apps.app_mut("app-1").unwrap().projects = projects;
        });
        given.unwrap();
    };
    give(Projects::Only(vec![shop.clone()]));
    let projects = rig.call("list_projects", json!({})).await.unwrap();
    assert_eq!(
        projects,
        json!({ "projects": [{ "id": shop, "name": "Shop" }] })
    );
    let chats = rig.call("list_chats", json!({})).await.unwrap();
    assert_eq!(chats["chats"][0]["chat"], format!("{shop}:{shop_chat}"));
    assert_eq!(
        (chats["chats"].as_array().unwrap().len(), &chats["leftOut"]),
        (1, &json!(0))
    );
    // Another project's reads exactly like one that doesn't exist.
    for project in [diary.as_str(), "P999"] {
        for tool in ["list_chats", "list_automations"] {
            let refused = rig.call(tool, json!({ "project": project })).await;
            assert_eq!(
                refused.unwrap_err(),
                "No such project. Use an id from list_projects."
            );
        }
        let search = json!({ "query": "chat", "project": project });
        assert!(rig.call("search_chats", search).await.is_err());
    }
    for chat in [
        format!("{diary}:{diary_chat}"),
        format!("{diary}:G999"),
        "x".into(),
    ] {
        let refused = rig.call("read_chat", json!({ "chat": chat })).await;
        assert_eq!(
            refused.unwrap_err(),
            "No such chat. Use an id from list_chats."
        );
    }

    give(Projects::All);
    let all = rig.call("list_projects", json!({})).await.unwrap();
    assert_eq!(all["projects"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_deleted_chat_is_not_found_until_its_undo() {
    let mut rig = rig(Level::Look, Projects::All);
    let [shop, _] = rig.with_chats();
    let paths = &rig.state.as_ref().unwrap().paths;
    let db = crate::storage::open_gxserver_database(paths).unwrap();
    let app = rig.app();
    let reference = format!("{}:{}", shop.0, shop.1);
    let found = || {
        let reach = Reach::of(rig.state.as_ref().unwrap(), &app).unwrap();
        reach.chat(&reference).is_ok()
    };
    assert!(found());
    crate::session_delete::mark(&db, &shop, crate::security::now_ms() as i64).unwrap();
    assert!(!found());
    let refused = rig.call("read_chat", json!({ "chat": reference })).await;
    assert_eq!(
        refused.unwrap_err(),
        "No such chat. Use an id from list_chats."
    );
    let chats = rig.call("list_chats", json!({})).await.unwrap();
    assert_eq!(chats["chats"].as_array().unwrap().len(), 1, "{chats}");
    crate::session_delete::unmark(&db, &shop).unwrap();
    assert!(found());
    let chats = rig.call("list_chats", json!({})).await.unwrap();
    assert_eq!(chats["chats"].as_array().unwrap().len(), 2, "{chats}");
}

#[tokio::test]
async fn ghostexs_own_places_are_out_of_reach_even_when_listed() {
    let mut rig = rig(Level::Look, Projects::All);
    rig.with_chats();
    let state = rig.state.clone().unwrap();
    let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let home = json!({ "name": "Home", "path": crate::resume_lookup::home_dir() });
    let home = repository
        .create_project(home.as_object().unwrap())
        .unwrap();
    let home = home["projectId"].as_str().unwrap().to_string();
    let bot = json!({ "name": "Bot", "path": rig.folder.path().join("bot"), "createIfMissing": true, "launchSettings": { "isBot": true, "gbotsBotId": "b_1" } });
    let _ = repository.create_project(bot.as_object().unwrap());
    let named = Projects::Only(vec![home.clone()]);
    for projects in [Projects::All, named] {
        let given = rig.runtime.store.change(|apps| {
            apps.app_mut("app-1").unwrap().projects = projects;
        });
        given.unwrap();
        let seen = rig.call("list_projects", json!({})).await.unwrap();
        assert!(!seen.to_string().contains(&home), "{seen}");
        let refused = rig.call("list_chats", json!({ "project": home })).await;
        assert!(refused.is_err());
    }
}

/// What the user may take away: the whole app, its sign-in, or the project Shop.
fn taken_away() -> [Closing; 3] {
    let app = || "app-1".to_string();
    [
        Closing::AppOff(app()),
        Closing::SignOut(app()),
        Closing::OnlyProjects(app(), Vec::new()),
    ]
}

#[tokio::test]
async fn a_look_that_waited_or_took_long_tells_nothing_the_user_took_away() {
    for name in ["read_chat", "list_chats", "list_projects"] {
        for held in ["turn", "reading"] {
            for closing in taken_away() {
                let what = format!("{name}, {held}, {closing:?}");
                let mut rig = rig(Level::Look, Projects::All);
                let [(shop, chat), _] = rig.with_chats();
                let only = Projects::Only(vec![shop.clone()]);
                let given = rig.runtime.store.change(|apps| {
                    apps.app_mut("app-1").unwrap().projects = only;
                });
                assert_eq!(given, Ok(()));
                let arguments = json!({ "chat": format!("{shop}:{chat}") });
                let told = |said: &Result<Value, String>| format!("{said:?}").contains("Shop");
                let look = || super::super::tools::run(&rig.runtime, "app-1", name, &arguments);
                assert!(told(&look().await), "{what}: it reads this otherwise");

                let runtime = rig.runtime.clone();
                let close = move || drop(runtime.store.close(closing));
                let said = if held == "turn" {
                    let turn = rig.runtime.turn_to_look("app-1").lock_owned().await;
                    let then = async {
                        // The look has been polled first and waits for its turn.
                        close();
                        drop(turn);
                    };
                    tokio::join!(biased; look(), then).0
                } else {
                    rig.runtime.while_reading(close);
                    look().await
                };
                assert!(rig.runtime.has_read() && !told(&said), "{what}: {said:?}");
            }
        }
    }
}

#[tokio::test]
async fn no_chat_starts_for_an_app_the_user_just_shut_out() {
    for closing in taken_away() {
        let mut rig = rig(Level::Start, Projects::All);
        let [(shop, _), _] = rig.with_chats();
        let runtime = rig.runtime.clone();
        rig.runtime
            .while_reading(move || drop(runtime.store.close(closing)));
        let asked = json!({ "project": shop, "text": "Hello" });
        assert!(rig.call("start_chat", asked).await.is_err());
        assert!(rig.runtime.has_read());
        let state = rig.state.as_ref().unwrap();
        let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let chats = repository.list_sessions(Some(&shop)).unwrap();
        assert_eq!(chats.len(), 1);
    }
}

#[tokio::test]
async fn switched_off_in_the_middle_of_a_call_counts() {
    let mut rig = rig(Level::Look, Projects::All);
    rig.with_chats();
    let before = rig.app();
    let off = Closing::AppOff("app-1".into());
    let _ = rig.runtime.store.close(off);
    let params = json!({ "name": "list_projects" });
    let called = call(&rig.runtime, &before, &params).await.ok().unwrap();
    assert_eq!(called["isError"], json!(true));
}
