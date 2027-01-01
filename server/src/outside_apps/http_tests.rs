//! Who may open the door and connect an app, and that closing always works. The service here uses
//! an own address on a free port, so nothing reaches a tunnel.

use super::super::door;
use super::super::oauth::SignIn;
use super::super::sign_in::{PageAnswer, Picked, Redeemed, SignIns};
use super::super::store::Store;
use super::*;

use serde_json::json;

struct Rig {
    service: Service,
    folder: tempfile::TempDir,
}

fn rig() -> Rig {
    let folder = tempfile::tempdir().unwrap();
    let service = Service::on_port(folder.path(), folder.path().join("state"), 0);
    Rig { service, folder }
}

fn owner() -> Principal {
    Principal::Owner {
        device_id: "app".into(),
    }
}

fn phone() -> Principal {
    Principal::Device {
        device_id: "phone".into(),
    }
}

/// Everybody who is not the user clicking in the app or on a paired phone.
fn others() -> Vec<Principal> {
    vec![
        Principal::LocalAgent,
        Principal::Session {
            project_id: "P1".into(),
            session_id: "G1".into(),
            role: crate::security::SessionRole::Agent,
        },
        Principal::Peer {
            server_id: "S2".into(),
            name: "Laptop".into(),
            user_acted: None,
        },
        Principal::Guest {
            share_id: "x".into(),
        },
        Principal::Extension {
            extension_id: "x".into(),
        },
        Principal::Anonymous,
    ]
}

impl Rig {
    async fn ask(&self, caller: &Principal, params: Value) -> Result<Value, (u16, String, String)> {
        answer(&self.service, caller, &params)
            .await
            .map_err(|Not(status, code, message)| (status.as_u16(), code.into(), message))
    }

    async fn window(&self) -> String {
        let open = json!({ "op": "openWindow", "way": "own", "address": "https://g.example.com" });
        let opened = self.ask(&owner(), open).await.unwrap();
        assert_eq!(opened["url"], "https://g.example.com/mcp");
        opened["windowId"].as_str().unwrap().to_string()
    }

    /// An app that is let in, as the door would do it.
    async fn connected(&self, level: &str, projects: Value) -> String {
        let window = self.window().await;
        let pick =
            json!({ "op": "pick", "windowId": window, "level": level, "projects": projects });
        self.ask(&owner(), pick).await.unwrap();
        let (code, _) = self.begun();
        let yes = json!({ "op": "decide", "windowId": window, "code": code, "yes": true });
        self.ask(&owner(), yes).await.unwrap();
        let app = json!({
            "id": "app-1", "name": "Claude", "returnHost": "claude.ai", "clientId": "client",
            "level": level, "enabled": true, "connectedAtMs": now_ms(),
            "projects": if projects == "all" { json!({ "kind": "all" }) } else { json!({ "kind": "only", "ids": projects }) },
        });
        let app = serde_json::from_value(app).unwrap();
        let added = (self.service.runtime.store).change(|apps| apps.add(app, now_ms()).is_some());
        assert_eq!(added, Ok(true));
        "app-1".into()
    }

    /// The characters and the page's secret of an app that began to sign in.
    fn begun(&self) -> (String, String) {
        let (_, code, secret) = self.begun_by();
        (code, secret)
    }

    /// As [`Self::begun`], with the app's own id first.
    fn begun_by(&self) -> (String, String, String) {
        let key = self
            .service
            .runtime
            .store
            .read(|apps| apps.signing_key.clone());
        let back = "https://claude.ai/api/mcp/auth_callback";
        let client = json!({ "client_name": "Claude", "redirect_uris": [back] });
        let client = oauth::register(&key, &client).ok().unwrap();
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", &client.id)
            .append_pair("redirect_uri", back)
            .append_pair("response_type", "code")
            .append_pair(
                "code_challenge",
                "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
            )
            .append_pair("code_challenge_method", "S256")
            .finish();
        let params = oauth::Params::parse(&query).unwrap();
        let sign_in = oauth::check_sign_in(&key, "https://g.example.com", &params);
        let sign_in = sign_in.ok().unwrap();
        let begun = (self.service.runtime).sign_ins(|all| all.begin(sign_in, now_ms()));
        let begun = begun.unwrap();
        (client.id, begun.code, begun.page_secret)
    }

    fn app(&self) -> Value {
        self.service.read()["apps"][0].clone()
    }
}

#[tokio::test]
async fn only_the_app_and_a_paired_phone_open_or_connect() {
    let rig = rig();
    let window = rig.window().await;
    let (code, secret) = rig.begun();
    let opening = [
        json!({ "op": "switchOn", "way": "tunnel" }),
        json!({ "op": "newAddress" }),
        json!({ "op": "openWindow" }),
        json!({ "op": "closeWindow", "windowId": window }),
        json!({ "op": "pick", "windowId": window, "level": "start", "projects": "all" }),
        json!({ "op": "look", "windowId": window, "code": code }),
        json!({ "op": "decide", "windowId": window, "code": code, "yes": true }),
    ];
    for caller in others() {
        for params in &opening {
            let refused = rig.ask(&caller, params.clone()).await.unwrap_err();
            assert_eq!(refused.0, 403, "{caller:?} {params}");
        }
    }
    let agent = rig.ask(&Principal::LocalAgent, opening[2].clone()).await;
    assert_eq!(
        agent.unwrap_err().2,
        "Open the Ghostex app on this computer, or pair a phone, first."
    );
    // None of it did anything: the window is still open, with nothing picked.
    let page = |secret: &str| (rig.service.runtime).sign_ins(|all| all.page(secret, now_ms()));
    assert_eq!(page(&secret), PageAnswer::Waiting);
    let nothing = rig.ask(&phone(), opening[6].clone()).await.unwrap_err();
    assert_eq!(nothing.1, "nothingPicked");

    let picked = json!({ "op": "pick", "windowId": window, "kind": "claude", "level": "send", "projects": ["P1"] });
    rig.ask(&phone(), picked).await.unwrap();
    let found = rig.ask(&phone(), opening[5].clone()).await.unwrap();
    assert_eq!(
        found,
        json!({
            "name": "Claude", "returnHost": "claude.ai", "unusualHost": false,
            "kind": "claude", "level": "send", "projects": ["P1"], "computers": [],
        })
    );
    rig.ask(&phone(), opening[6].clone()).await.unwrap();
    assert!(matches!(page(&secret), PageAnswer::Go(_)));
}

#[tokio::test]
async fn an_agent_may_take_away_but_never_give() {
    let rig = rig();
    let id = rig.connected("send", json!(["P1", "P2"])).await;
    let set = |more: Value| {
        let mut params = json!({ "op": "setApp", "appId": id });
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    let agent = Principal::LocalAgent;
    for more in [
        json!({ "level": "start" }),
        json!({ "projects": "all" }),
        json!({ "projects": ["P1", "P3"] }),
        // Less in one way doesn't hide more in another.
        json!({ "level": "look", "projects": "all" }),
    ] {
        let refused = rig.ask(&agent, set(more.clone())).await.unwrap_err();
        assert_eq!(refused.1, "ownerOnly", "{more}");
        assert_eq!(rig.app()["level"], "send", "{more}");
    }
    let less = json!({ "level": "look", "projects": ["P2"], "enabled": false });
    rig.ask(&agent, set(less)).await.unwrap();
    let app = rig.app();
    assert_eq!(
        (&app["level"], &app["enabled"]),
        (&json!("look"), &json!(false))
    );
    assert_eq!(app["projects"], json!(["P2"]));
    let on = rig.ask(&agent, set(json!({ "enabled": true }))).await;
    assert_eq!(on.unwrap_err().1, "ownerOnly");

    let more = json!({ "level": "start", "projects": "all", "enabled": true });
    rig.ask(&owner(), set(more)).await.unwrap();
    let app = rig.app();
    assert_eq!(
        (&app["level"], &app["projects"]),
        (&json!("start"), &json!("all"))
    );

    let remove = json!({ "op": "remove", "appId": id });
    rig.ask(&agent, remove.clone()).await.unwrap();
    assert_eq!(rig.service.read()["apps"], json!([]));
    assert_eq!(rig.ask(&agent, remove).await.unwrap_err().0, 404);
}

#[tokio::test]
async fn off_closes_the_door_for_good() {
    let rig = rig();
    let id = rig.connected("look", json!("all")).await;
    let off = rig
        .ask(&Principal::LocalAgent, json!({ "op": "off" }))
        .await;
    let off = off.unwrap();
    assert_eq!((&off["on"], &off["url"]), (&json!(false), &Value::Null));
    assert_eq!(off["apps"][0]["id"], json!(id), "nobody is forgotten");
    let store = Store::load(rig.folder.path());
    assert!(store.read(|apps| !apps.on && apps.own_address.is_some()));
    let on = json!({ "op": "switchOn" });
    let refused = rig.ask(&Principal::LocalAgent, on.clone()).await;
    assert_eq!(refused.unwrap_err().1, "ownerOnly");
    let on = rig.ask(&owner(), on).await.unwrap();
    assert_eq!(
        on["url"], "https://g.example.com/mcp",
        "the same way as before"
    );
}

#[tokio::test]
async fn a_window_without_a_new_app_leaves_nothing_open() {
    let rig = rig();
    rig.connected("look", json!("all")).await;
    rig.service.look_after().await;
    assert_eq!(rig.service.read()["on"], json!(true), "an app came of it");
    rig.ask(&owner(), json!({ "op": "off" })).await.unwrap();

    // Off, and a window for another app: the old one would come in with it, so that is said, and
    // nothing stays open when the window ends without an app.
    let open = json!({ "op": "openWindow" });
    let opened = rig.ask(&owner(), open.clone()).await.unwrap();
    assert_eq!(opened["letsInAgain"], json!(["Claude"]));
    rig.service.look_after().await;
    assert_eq!(rig.service.read()["on"], json!(true), "the window is open");
    // gxserver starts again in those ten minutes.
    let restarted = Service::on_port(rig.folder.path(), rig.folder.path().join("state"), 0);
    restarted.look_after().await;
    assert_eq!(restarted.read()["on"], json!(false));
    let close = json!({ "op": "closeWindow", "windowId": opened["windowId"] });
    rig.ask(&owner(), close).await.unwrap();
    rig.service.look_after().await;
    let after = rig.service.read();
    assert_eq!((&after["on"], &after["url"]), (&json!(false), &Value::Null));

    // Switched on by the user, it stays on behind a window.
    let on = json!({ "op": "switchOn" });
    rig.ask(&owner(), on.clone()).await.unwrap();
    let opened = rig.ask(&owner(), open.clone()).await.unwrap();
    assert_eq!(opened["letsInAgain"], json!([]));
    let close = json!({ "op": "closeWindow", "windowId": opened["windowId"] });
    rig.ask(&owner(), close).await.unwrap();
    rig.service.look_after().await;
    assert_eq!(rig.service.read()["on"], json!(true));
    // And the switch counts while a window that opened the door is still there.
    rig.ask(&owner(), json!({ "op": "off" })).await.unwrap();
    let opened = rig.ask(&owner(), open).await.unwrap();
    rig.ask(&owner(), on).await.unwrap();
    let close = json!({ "op": "closeWindow", "windowId": opened["windowId"] });
    rig.ask(&owner(), close).await.unwrap();
    rig.service.look_after().await;
    assert_eq!(rig.service.read()["on"], json!(true));
}

/// An app whose code was used this moment and that isn't stored yet.
async fn between_code_and_list(rig: &Rig) -> (String, SignIn, Picked) {
    let window = rig.window().await;
    let pick = json!({ "op": "pick", "windowId": window, "level": "look", "projects": "all" });
    rig.ask(&owner(), pick).await.unwrap();
    let (client, typed, secret) = rig.begun_by();
    let yes = json!({ "op": "decide", "windowId": window, "code": typed, "yes": true });
    rig.ask(&owner(), yes).await.unwrap();
    let runtime = &rig.service.runtime;
    let PageAnswer::Go(location) = runtime.sign_ins(|all| all.page(&secret, now_ms())) else {
        panic!("the page doesn't go on");
    };
    let location = url::Url::parse(&location).unwrap();
    let code = location.query_pairs().find(|(name, _)| name == "code");
    let code = code.unwrap().1.into_owned();
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let used = |all: &mut SignIns| all.redeem(&code, &client, None, verifier, "app-1", now_ms());
    let Redeemed::Good { sign_in, picked } = runtime.sign_ins(used) else {
        panic!("the code is good");
    };
    (code, sign_in, picked)
}

#[tokio::test]
async fn the_door_stays_open_while_the_first_app_is_stored() {
    let rig = rig();
    let (code, sign_in, picked) = between_code_and_list(&rig).await;
    rig.service.look_after().await;
    assert_eq!(rig.service.read()["on"], json!(true));
    let runtime = &rig.service.runtime;
    let tokens = door::let_in(runtime, &code, "app-1".into(), sign_in, picked, now_ms());
    assert!(tokens.is_ok());
    rig.service.look_after().await;
    let after = rig.service.read();
    assert_eq!(
        (&after["on"], &after["apps"][0]["id"]),
        (&json!(true), &json!("app-1"))
    );
}

#[tokio::test]
async fn off_keeps_out_an_app_that_is_just_being_stored() {
    let rig = rig();
    let (code, sign_in, picked) = between_code_and_list(&rig).await;
    rig.ask(&owner(), json!({ "op": "off" })).await.unwrap();
    let runtime = &rig.service.runtime;
    let tokens = door::let_in(runtime, &code, "app-1".into(), sign_in, picked, now_ms());
    assert_eq!(tokens.err().map(|no| no.error), Some("invalid_grant"));
    assert_eq!(rig.service.read()["apps"], json!([]));
    // Nor is it on the disk, to come back with a restart.
    let store = Store::load(rig.folder.path());
    assert_eq!(store.read(|apps| apps.apps().count()), 0);
}

#[tokio::test]
async fn another_address_is_refused_while_apps_know_the_old_one() {
    let rig = rig();
    let on = json!({ "op": "switchOn" });
    let nobody = rig.ask(&owner(), on).await.unwrap_err();
    assert_eq!(nobody.2, "Connect an app first.");
    rig.connected("look", json!("all")).await;
    let mut other =
        json!({ "op": "openWindow", "way": "own", "address": "https://new.example.com" });
    let refused = rig.ask(&owner(), other.clone()).await.unwrap_err();
    assert_eq!((refused.0, refused.1.as_str()), (409, "movesApps"));
    assert_eq!(rig.service.read()["url"], "https://g.example.com/mcp");
    let new = rig.ask(&owner(), json!({ "op": "newAddress" })).await;
    assert!(new.unwrap_err().2.contains("your own address"));
    other["moveApps"] = json!("true");
    assert_eq!(
        rig.ask(&owner(), other.clone()).await.unwrap_err().1,
        "badRequest"
    );
    other["moveApps"] = json!(true);
    let moved = rig.ask(&owner(), other).await.unwrap();
    assert_eq!(moved["url"], "https://new.example.com/mcp");
}

#[tokio::test]
async fn a_change_writes_only_what_it_names() {
    let rig = rig();
    let id = rig.connected("look", json!(["P1"])).await;
    let set = |name: &str, value: Value| {
        let mut params = json!({ "op": "setApp", "appId": id });
        params[name] = value;
        params
    };
    for (name, value) in [
        ("enabled", json!("false")),
        ("level", json!(3)),
        ("projects", json!("P1")),
    ] {
        let wrong = rig.ask(&owner(), set(name, value)).await.unwrap_err();
        assert_eq!(wrong.0, 400, "{name}");
    }
    // The phone switches it off between Settings' reading and writing: here simply before.
    rig.ask(&phone(), set("enabled", json!(false)))
        .await
        .unwrap();
    let more = set("projects", json!(["P1", "P2"]));
    rig.ask(&owner(), more).await.unwrap();
    let app = rig.app();
    assert_eq!(app["projects"], json!(["P1", "P2"]));
    assert_eq!(
        (&app["enabled"], &app["level"]),
        (&json!(false), &json!("look"))
    );
}

#[tokio::test]
async fn an_old_problem_goes_with_the_next_opening() {
    let taken = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = taken.local_addr().unwrap().port();
    let folder = tempfile::tempdir().unwrap();
    let service = Service::on_port(folder.path(), folder.path().join("state"), port);
    let rig = Rig { service, folder };
    (rig.service.runtime.store)
        .change(|apps| {
            apps.on = true;
            apps.own_address = Some("https://g.example.com".into());
            apps.route_name = Some("apps-x".into());
        })
        .unwrap();
    rig.service.runtime.sign_ins(|all| all.open(now_ms()));
    rig.service.look_after().await;
    assert!(rig.service.read()["problem"].is_string());
    drop(taken);
    let opened = rig.ask(&owner(), json!({ "op": "openWindow" })).await;
    assert_eq!(opened.unwrap()["problem"], Value::Null);
}

#[tokio::test]
async fn a_failed_opening_leaves_no_window_behind() {
    let rig = rig();
    for address in ["http://g.example.com", "https://localhost", "https://a.b/x"] {
        let open = json!({ "op": "openWindow", "way": "own", "address": address });
        assert!(rig.ask(&owner(), open).await.is_err(), "{address}");
    }
    assert!((rig.service.runtime).sign_ins(|all| all.is_idle(now_ms())));
    assert_eq!(rig.service.read()["on"], json!(false));
}

#[tokio::test]
async fn a_full_list_is_said_before_the_yes() {
    let rig = rig();
    let id = rig.connected("look", json!("all")).await;
    let app = (rig.service.runtime.store).read(|apps| apps.app(&id).cloned().unwrap());
    let filled = rig.service.runtime.store.change(|apps| {
        for n in 1..super::super::store::APPS_MAX {
            let mut app = app.clone();
            (app.id, app.client_id) = (format!("app-{n}x"), format!("client-{n}"));
            assert!(apps.add(app, now_ms()).is_some());
        }
        apps.has_room_for("client-1") && !apps.has_room_for("new")
    });
    assert_eq!(filled, Ok(true));
    let window = rig.window().await;
    let (code, _) = rig.begun();
    for op in ["look", "decide"] {
        let ask = json!({ "op": op, "windowId": window, "code": code, "yes": true });
        let refused = rig.ask(&owner(), ask).await.unwrap_err();
        assert!(refused.2.contains("Remove one"), "{op}: {}", refused.2);
    }
}

#[tokio::test]
async fn with_the_touch_id_switch_on_no_yes_counts_without_the_check() {
    let rig = rig();
    let app = rig.connected("look", json!(["shop"])).await;
    let paths = crate::paths::get_gxserver_paths(Some(rig.folder.path().join("ghostex")));
    let state = crate::server::tests::helpers::test_app_state(paths);
    rig.service.runtime.work_in(&state);
    let switch = |on: bool| {
        let folder = &state.paths.app_config_dir;
        std::fs::create_dir_all(folder).unwrap();
        let settings = json!({ "approvalsRequirePresence": on, "of": "a test" });
        let file = folder.join(crate::shared_settings_file::SETTINGS_FILE_NAME);
        std::fs::write(file, settings.to_string()).unwrap();
    };
    let refused = |answer: Result<Value, (u16, String, String)>| {
        answer.is_err_and(|(status, code, _)| (status, code.as_str()) == (403, "presenceRequired"))
    };
    switch(true);

    let more = json!({ "op": "setApp", "appId": app, "level": "start" });
    let window = rig.window().await;
    let pick = json!({ "op": "pick", "windowId": window, "level": "look", "projects": ["shop"] });
    rig.ask(&phone(), pick).await.unwrap();
    let (code, _) = rig.begun();
    let yes = json!({ "op": "decide", "windowId": window, "code": code, "yes": true });
    for caller in [owner(), phone()] {
        for asked in [&more, &yes, &json!({ "op": "switchOn" })] {
            assert!(refused(rig.ask(&caller, asked.clone()).await), "{asked}");
            let mut said = asked.clone();
            said["confirmed"] = json!(false);
            assert!(refused(rig.ask(&caller, said).await), "{asked}");
        }
    }
    assert_eq!(rig.app()["level"], "look");

    // Taking away never asks, and a yes with the check counts.
    let less = json!({ "op": "setApp", "appId": app, "projects": [] });
    rig.ask(&phone(), less).await.unwrap();
    let mut said = more.clone();
    said["confirmed"] = json!(true);
    rig.ask(&phone(), said).await.unwrap();
    assert_eq!(rig.app()["level"], "start");
    let mut said = yes.clone();
    said["confirmed"] = json!(true);
    rig.ask(&phone(), said).await.unwrap();

    // While they are off, opening the window lets the ones from before in again: a yes too.
    let own = json!({ "op": "openWindow", "way": "own", "address": "https://g.example.com" });
    rig.ask(&phone(), own.clone()).await.unwrap();
    rig.ask(&phone(), json!({ "op": "off" })).await.unwrap();
    assert!(refused(rig.ask(&phone(), own.clone()).await));
    let mut said = own.clone();
    said["confirmed"] = json!(true);
    let opened = rig.ask(&phone(), said).await.unwrap();
    assert!(!opened["letsInAgain"].as_array().unwrap().is_empty());
}
