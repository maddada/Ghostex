//! A made-up app against the real listener on loopback: register, sign in, get tokens, and every
//! way that must not work.

use super::super::sign_in::Picked;
use super::super::store::{Level, Projects};
use super::*;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ORIGIN: &str = "https://apps.example.test";
const BACK: &str = "https://claude.ai/api/mcp/auth_callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

struct Rig {
    runtime: Arc<Runtime>,
    door: Door,
    told: Arc<Mutex<Vec<Note>>>,
    _folder: tempfile::TempDir,
}

struct Got {
    status: u16,
    head: String,
    body: String,
}

impl Got {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_default()
    }

    fn text(&self, name: &str) -> String {
        self.json()[name].as_str().unwrap_or_default().to_string()
    }
}

async fn rig() -> Rig {
    let folder = tempfile::tempdir().unwrap();
    let told = Arc::new(Mutex::new(Vec::new()));
    let notes = told.clone();
    let runtime = Arc::new(Runtime::new(
        Store::load(folder.path()),
        Box::new(move |note| notes.lock().unwrap().push(note)),
    ));
    runtime.store.change(|apps| apps.on = true).unwrap();
    let door = serve(runtime.clone(), ORIGIN.into(), bind(0).await.unwrap()).unwrap();
    Rig {
        runtime,
        door,
        told,
        _folder: folder,
    }
}

impl Rig {
    async fn send(&self, line: &str, headers: &str, body: &str) -> Got {
        self.raw(&format!(
            "{line} HTTP/1.1\r\nhost: apps.example.test\r\nconnection: close\r\ncontent-length: {}\r\n{headers}\r\n{body}",
            body.len()
        ))
        .await
    }

    async fn raw(&self, request: &str) -> Got {
        let mut stream = tokio::net::TcpStream::connect(self.door.address)
            .await
            .unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer).await;
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
        Got {
            status: head
                .split(' ')
                .nth(1)
                .and_then(|status| status.parse().ok())
                .unwrap_or(0),
            head: head.to_ascii_lowercase(),
            body: body.to_string(),
        }
    }

    async fn register(&self) -> String {
        let body = json!({ "client_name": "Claude", "redirect_uris": [BACK] }).to_string();
        let got = self.send("POST /oauth/register", "", &body).await;
        assert_eq!(got.status, 201, "{}", got.body);
        got.text("client_id")
    }

    async fn authorize(&self, client_id: &str) -> Got {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", BACK)
            .append_pair("response_type", "code")
            .append_pair("code_challenge", CHALLENGE)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", "s1")
            .finish();
        self.send(&format!("GET /oauth/authorize?{query}"), "", "")
            .await
    }

    async fn status(&self, secret: &str) -> Got {
        let body = json!({ "secret": secret }).to_string();
        self.send("POST /oauth/status", "", &body).await
    }

    async fn trade(&self, values: &[(&str, &str)]) -> Got {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(values)
            .finish();
        self.send("POST /oauth/token", "", &body).await
    }

    fn window(&self) -> String {
        self.runtime.sign_ins(|all| {
            let id = all.open(now_ms());
            let picked = Picked {
                kind: Some("claude".into()),
                level: Level::Send,
                projects: Projects::All,
                computers: Vec::new(),
            };
            all.pick(&id, picked, now_ms()).unwrap();
            id
        })
    }

    async fn code(&self, client_id: &str) -> String {
        let window = self.window();
        let page = self.authorize(client_id).await;
        let (code, secret) = shown(&page);
        assert_eq!(self.status(&secret).await.text("state"), "waiting");
        self.runtime
            .sign_ins(|all| all.decide(&window, &code, true, now_ms()))
            .unwrap();
        let go = self.status(&secret).await;
        let location = url::Url::parse(&go.text("location")).unwrap();
        assert!(location.as_str().starts_with(BACK));
        assert_eq!(self.status(&secret).await.text("state"), "over");
        let value = |name: &str| {
            let found = location.query_pairs().find(|(known, _)| known == name);
            found.unwrap().1.into_owned()
        };
        assert_eq!(
            (value("state").as_str(), value("iss").as_str()),
            ("s1", ORIGIN)
        );
        value("code")
    }

    async fn call(&self, token: &str) -> Got {
        let header = format!("authorization: Bearer {token}\r\n");
        self.send(
            "POST /mcp",
            &header,
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}",
        )
        .await
    }
}

/// The six characters and the secret on the sign-in page.
fn shown(page: &Got) -> (String, String) {
    let boxes = page.body.split("aria-label=\"Code\">").nth(1).unwrap();
    let boxes = boxes.split("</div>").next().unwrap();
    let code = boxes.replace("<span>", "").replace("</span>", "");
    let secret = page.body.split("\"secret\":\"").nth(1).unwrap();
    (code, secret.split('"').next().unwrap().to_string())
}

#[tokio::test]
async fn an_app_signs_in_with_the_users_code_and_only_then() {
    let rig = rig().await;
    let unsigned = rig.call("nothing").await;
    assert_eq!(unsigned.status, 401);
    assert!(unsigned.head.contains(
        "resource_metadata=\"https://apps.example.test/.well-known/oauth-protected-resource/mcp\""
    ));
    let client = rig.register().await;
    let closed = rig.authorize(&client).await;
    assert!(closed.body.contains("Open Ghostex first") && !closed.head.contains("location:"));

    let code = rig.code(&client).await;
    let grant = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", client.as_str()),
        ("code_verifier", VERIFIER),
    ];
    let tokens = rig.trade(&grant).await;
    assert_eq!(tokens.status, 200, "{}", tokens.body);
    assert!(tokens.head.contains("cache-control: no-store"));
    let access = tokens.text("access_token");
    assert_eq!(rig.call(&access).await.status, 200);
    let level = rig
        .runtime
        .store
        .read(|apps| apps.apps().next().unwrap().level);
    assert_eq!(level, Level::Send);

    // The code a second time: somebody copied it, so the app is out and the user hears it.
    assert_eq!(rig.trade(&grant).await.text("error"), "invalid_grant");
    assert_eq!(rig.call(&access).await.status, 401);
    let told = rig.told.lock().unwrap().clone();
    assert!(matches!(
        told.as_slice(),
        [Note::Connected { .. }, Note::CopyUsed { .. }]
    ));
}

#[tokio::test]
async fn tokens_renew_and_signing_out_ends_them() {
    let rig = rig().await;
    let client = rig.register().await;
    let code = rig.code(&client).await;
    let wrong = "x".repeat(43);
    let mut grant = vec![
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", client.as_str()),
        ("code_verifier", wrong.as_str()),
    ];
    assert_eq!(rig.trade(&grant).await.status, 400);
    grant[3].1 = VERIFIER;
    assert_eq!(rig.trade(&grant).await.status, 400, "a wrong try spends it");

    let code = rig.code(&client).await;
    grant[1].1 = &code;
    let first = rig.trade(&grant).await;
    let refresh = first.text("refresh_token");
    let renew = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
        ("client_id", client.as_str()),
    ];
    let second = rig.trade(&renew).await;
    let access = second.text("access_token");
    assert_eq!(rig.call(&access).await.status, 200);
    let mut foreign = renew;
    foreign[2].1 = "someone-else";
    assert_eq!(rig.trade(&foreign).await.status, 400);
    assert_eq!(rig.call(&access).await.status, 200);

    let body = format!("token={}", second.text("refresh_token"));
    assert_eq!(rig.send("POST /oauth/revoke", "", &body).await.status, 200);
    assert_eq!(rig.call(&access).await.status, 401);
}

#[tokio::test]
async fn only_the_public_host_and_the_known_paths_answer() {
    let rig = rig().await;
    let get = "GET /.well-known/oauth-authorization-server";
    let good = rig.send(get, "", "").await;
    assert_eq!(good.text("issuer"), ORIGIN);
    for host in [
        "host: 127.0.0.1\r\n",
        "host: evil.example\r\n",
        "",
        "host: apps.example.test\r\nhost: evil.example\r\n",
    ] {
        let request = format!("{get} HTTP/1.1\r\n{host}connection: close\r\n\r\n");
        let got = rig.raw(&request).await;
        assert!(matches!(got.status, 400 | 421), "{host}: {}", got.status);
    }
    for (line, status) in [
        ("GET /", 404),
        ("GET /api/health", 404),
        ("POST /api/listSessions", 404),
        ("GET /mcp", 405),
        ("DELETE /mcp", 405),
        ("GET /oauth/token", 405),
        ("OPTIONS /oauth/token", 405),
    ] {
        let got = rig.send(line, "", "").await;
        assert_eq!(got.status, status, "{line}");
        assert!(!got.head.contains("access-control-"), "{line}");
    }
    let site = "origin: https://evil.example\r\n";
    assert_eq!(rig.send("POST /mcp", site, "{}").await.status, 403);
    assert_eq!(rig.send("POST /oauth/status", site, "{}").await.status, 403);
    let long = "x".repeat(OAUTH_BODY_MAX + 1);
    assert_eq!(
        rig.send("POST /oauth/register", "", &long).await.status,
        413
    );
}

#[tokio::test]
async fn switching_off_closes_everything_at_once() {
    let rig = rig().await;
    let get = "GET /.well-known/oauth-authorization-server";
    let _ = rig.runtime.store.close(Closing::Off);
    assert_eq!(rig.send(get, "", "").await.status, 404);
    // Its port is free again at once, also with every place taken.
    let port = rig.door.address.port();
    let mut open = Vec::new();
    for _ in 0..CONNECTIONS_MAX + 1 {
        open.push(tokio::net::TcpStream::connect(rig.door.address).await);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    timeout(Duration::from_secs(5), rig.door.close())
        .await
        .expect("closes at once");
    bind(port).await.expect("the port is free");
}

#[tokio::test]
async fn strangers_cannot_hold_up_a_connected_app() {
    let rig = rig().await;
    let client = rig.register().await;
    let code = rig.code(&client).await;
    let tokens = rig
        .trade(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", &client),
            ("code_verifier", VERIFIER),
        ])
        .await;
    let now = now_ms();
    for counted in [
        Counted::Open,
        Counted::Register,
        Counted::Revoke,
        Counted::UnknownPage,
    ] {
        while rig.runtime.may(counted, now) {}
    }
    // An app whose token ended has to hear that, or it never renews.
    let ended = rig.call("nothing").await;
    assert_eq!(ended.status, 401);
    assert!(ended.head.contains("invalid_token"));
    assert_eq!(rig.status("nothing").await.status, 429);
    assert_eq!(rig.call(&tokens.text("access_token")).await.status, 200);
    let refresh = tokens.text("refresh_token");
    let renewed = rig
        .trade(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &client),
        ])
        .await;
    assert_eq!(renewed.status, 200);

    // An app in a loop doesn't keep the disk busy.
    let id = (rig.runtime.store).read(|apps| apps.apps().next().unwrap().id.clone());
    while rig.runtime.app_may_renew(&id, now_ms()) {}
    let mut again = vec![("grant_type", "refresh_token"), ("client_id", &client)];
    let newest = renewed.text("refresh_token");
    again.push(("refresh_token", &newest));
    assert_eq!(rig.trade(&again).await.status, 503);
    again[2].1 = "made up";
    assert_eq!(rig.trade(&again).await.text("error"), "invalid_grant");
}
