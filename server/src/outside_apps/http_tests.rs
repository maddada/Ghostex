//! Who may open the door and connect an app, and that closing always works. The service here uses
//! an own address on a free port, so nothing reaches a tunnel.

use super::super::sign_in::PageAnswer;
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
        (begun.code, begun.page_secret)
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
            "kind": "claude", "level": "send", "projects": ["P1"],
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
